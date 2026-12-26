//! [`Input`]: a port opened for reading.

use std::any::Any;
use std::sync::Arc;

use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;

use crate::core::Owner;
use crate::custom::InputInterface;
use crate::input_state::InputState;
use crate::{Arrival, Error, PortId};

/// A port opened to receive what it sends, such as a keyboard.
///
/// [`Client::open_input`](crate::Client::open_input) opens one. What the port sends is queued as
/// [`Arrival`]s, and [`next_event`](Self::next_event) takes them, oldest first, without waiting.
/// [`Builder::notify`](crate::Builder::notify) says when something may be there. If arrivals come
/// faster than you read them, the excess is discarded and counted in [`losses`](Self::losses).
///
/// # Examples
///
/// Print each packet and when it arrived:
///
/// ```no_run
/// # fn print_all(input: &tutti_midi_os::Input) {
/// while let Some(arrival) = input.next_event() {
///     let micros = arrival.arrived_at.as_micros();
///     println!("{:08x?} at {micros} us", arrival.ump.words());
/// }
/// # }
/// ```
///
/// # What arrives
///
/// A port that speaks MIDI 1.0 as bytes (WinMM, Web MIDI) is delivered as MIDI 1.0 packets:
/// System (message type 0x1), Channel Voice (0x2) and System Exclusive 7-bit (0x3). They are all on
/// Group 1, because a byte stream has no groups. Nothing is converted to MIDI 2.0.
///
/// The port's protocol ([`Port::protocol`](crate::Port::protocol)) decides what is delivered
/// (M2-104 sections 3.2 and 3.3.1):
///
/// | Port speaks | Counted lost, not delivered |
/// |---|---|
/// | MIDI 1.0 | message type 0x4 (MIDI 2.0 Channel Voice) |
/// | MIDI 2.0 | message type 0x2 (MIDI 1.0 Channel Voice) |
/// | not yet agreed (`None`) | nothing |
///
/// A byte-stream backend also counts what has no bytes there.
///
/// # Closing and dropping
///
/// [`close`](Self::close) releases the port and tells you whether that worked. Dropping the input
/// releases it too, without a result and without waiting. An `Input` keeps working after the
/// [`Client`](crate::Client) value is dropped.
///
/// # Platform-specific behavior
///
/// `Input` is `Send` and `Sync`, except on `wasm32-unknown-unknown`, where it is neither.
#[derive(Debug)]
pub struct Input {
    owner: Arc<Owner>,
    state: Arc<InputState>,
    backend: Arc<dyn InputInterface>,
    port: PortId,
    protocol: Option<Protocol>,
}

impl Input {
    pub(crate) fn new(
        owner: Arc<Owner>,
        state: Arc<InputState>,
        backend: Arc<dyn InputInterface>,
        port: PortId,
        protocol: Option<Protocol>,
    ) -> Self {
        Self {
            owner,
            state,
            backend,
            port,
            protocol,
        }
    }

    /// Returns the object your own backend made for this input, if it is a `T`.
    ///
    /// Returns `None` for a built-in backend or another type. See the [`custom`](crate::custom)
    /// module, whose example does the same for an output.
    #[must_use]
    pub fn as_custom<T: InputInterface>(&self) -> Option<&T> {
        (&*self.backend as &dyn Any).downcast_ref()
    }

    /// Removes and returns the oldest [`Arrival`], or `None` if there is none.
    ///
    /// Like [`std::sync::mpsc::Receiver::try_recv`], it never waits.
    ///
    /// # Examples
    ///
    /// Print the number of each key pressed (60 is middle C):
    ///
    /// ```no_run
    /// use tutti_midi_os::tutti_ump::Message;
    ///
    /// # fn demo(input: &tutti_midi_os::Input) {
    /// while let Some(arrival) = input.next_event() {
    ///     if let Ok(message) = Message::try_from(arrival.ump)
    ///         && let Some((_channel, note)) = message.started_note()
    ///     {
    ///         println!("note {}", note.get());
    ///     }
    /// }
    /// # }
    /// ```
    pub fn next_event(&self) -> Option<Arrival> {
        self.state.arrivals.pop()
    }

    /// Returns the id of the port this input reads.
    #[must_use]
    pub fn port(&self) -> PortId {
        self.port
    }

    /// Returns the protocol the port spoke when the input was opened.
    ///
    /// `None` if none was agreed; see [`Port::protocol`](crate::Port::protocol).
    #[must_use]
    pub fn protocol(&self) -> Option<Protocol> {
        self.protocol
    }

    /// Returns how many arrivals were lost.
    ///
    /// An arrival is lost if the queue was full, if the system's data was unreadable or invalid, or
    /// if the port's protocol does not use it. The count only grows, and what arrives after the
    /// input is closed is not counted.
    ///
    /// # Platform-specific behavior
    ///
    /// On WinMM and in a browser a System Exclusive message longer than
    /// [`sysex_capacity`](crate::Builder::sysex_capacity) is lost too.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.state.losses()
    }

    /// Returns `true` if no more will be delivered.
    ///
    /// That is so if the input or the client was closed, the port is gone, or delivery failed.
    /// [`error`](Self::error) says why, if an error ended it.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.state.status.is_closed() || self.owner.core.is_closed()
    }

    /// Returns the error that stopped delivery, if one did.
    ///
    /// The [`Builder::notify`](crate::Builder::notify) function is called when it happens.
    /// Unplugging the device gives [`Error::NotFound`].
    ///
    /// # Examples
    ///
    /// Tell an unplugged device from another failure:
    ///
    /// ```no_run
    /// use tutti_midi_os::Error;
    ///
    /// # fn demo(input: &tutti_midi_os::Input) {
    /// match input.error() {
    ///     Some(Error::NotFound(port)) => println!("port {port} was unplugged"),
    ///     Some(error) => println!("delivery failed: {error}"),
    ///     None => println!("no error"),
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.state
            .status
            .error()
            .or_else(|| self.owner.core.status.error())
    }

    /// Releases the port and waits until the system has let go of it.
    ///
    /// It waits at most [`Builder::close_timeout`](crate::Builder::close_timeout). Arrivals you
    /// have not read are dropped.
    ///
    /// Do not call it from the [`Builder::notify`](crate::Builder::notify) function: the release is
    /// made by the thread that calls that function, or waits for it.
    ///
    /// # Platform-specific behavior
    ///
    /// Linux waits for the sequencer to release the port. WinMM waits for the driver, up to the
    /// timeout for each of three steps: callbacks in progress, the thread that returns buffers, and
    /// the close itself (`midiInClose`). Windows MIDI Services waits for nothing.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if the port is not released in time, and [`Error::Os`] if the system
    /// refuses to close it.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(input: tutti_midi_os::Input) -> Result<(), tutti_midi_os::Error> {
    /// input.close()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn close(self) -> Result<(), Error> {
        self.state.status.close();
        self.owner.core.guarded_close(|| self.backend.close())
    }
}

impl Drop for Input {
    /// Closes the input's state, so the backend delivers nothing more, then has the backend let go
    /// of the port without waiting (`release`, which does nothing the second time).
    fn drop(&mut self) {
        self.state.status.close();
        self.owner.core.guarded(|| self.backend.release());
    }
}
