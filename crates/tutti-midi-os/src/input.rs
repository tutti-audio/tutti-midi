//! [`Input`]: a port opened for reading.

use std::any::Any;
use std::sync::Arc;

use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;

use crate::core::Owner;
use crate::custom::InputInterface;
use crate::input_state::InputState;
use crate::{Arrival, Error, PortId};

/// A port opened for input: the packets the port sends arrive here as [`Arrival`]s.
///
/// [`Client::open_input`](crate::Client::open_input) opens one. The crate's thread, or the
/// system's, queues what the port sends; [`next_event`](Self::next_event) takes it, oldest first, and never
/// waits. [`Builder::notify`](crate::Builder::notify) says when something may be waiting. If
/// arrivals come faster than they are read, the excess is discarded and counted in
/// [`losses`](Self::losses).
///
/// A MIDI 1.0 source arrives as MIDI 1.0 UMP (message types 0x1, 0x2 and 0x3; a byte stream is on
/// Group 1). Nothing is converted to MIDI 2.0 here. The Protocol of the port
/// ([`Port::protocol`](crate::Port::protocol)) decides what is delivered (M2-104 sections 3.2 and
/// 3.3.1): on a MIDI 1.0 port a Type 0x4 packet, and on a MIDI 2.0 port a Type 0x2 packet, is not
/// delivered but counted in [`losses`](Self::losses); on a port whose protocol is not agreed
/// (`None`) everything the system sends is delivered. A backend whose wire is a MIDI 1.0 byte
/// stream also counts lost what has no bytes there.
///
/// # Closing and dropping
///
/// [`close`](Self::close) releases the port and returns the result of the release. Dropping the
/// input does the same without a result, and never waits. The handle keeps the client's state, so
/// it outlives the [`Client`](crate::Client) value; what delivers to the client stops when the last
/// of them is gone.
///
/// # Thread safety
///
/// `Input` is `Send` and `Sync`, except on `wasm32-unknown-unknown`, where a browser's MIDI objects
/// cannot cross threads and it is neither.
///
/// # Examples
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let client = tutti_midi_os::Client::open()?;
/// # while !matches!(client.next_event(), Some(tutti_midi_os::Event::Ready)) {
/// #     std::thread::yield_now();
/// # }
/// let port = client.ports().into_iter().find(|port| port.direction.is_input()).unwrap();
/// let input = client.open_input(&port)?;
/// while let Some(arrival) = input.next_event() {
///     println!("{:08x?} at {} us", arrival.ump.words(), arrival.at.as_micros());
/// }
/// input.close()?;
/// # Ok(())
/// # }
/// ```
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

    /// The backend [`Builder::custom`](crate::Builder::custom) made this input as, as the type `T`
    /// the backend returned from
    /// [`open_input`](crate::custom::ClientInterface::open_input), or `None` for a built-in
    /// backend or another type.
    #[must_use]
    pub fn as_custom<T: InputInterface>(&self) -> Option<&T> {
        (&*self.backend as &dyn Any).downcast_ref()
    }

    /// Removes and returns the oldest [`Arrival`], or `None` if there is none. It never waits.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(input: &tutti_midi_os::Input) {
    /// while let Some(arrival) = input.next_event() {
    ///     println!("{:08x?}", arrival.ump.words());
    /// }
    /// # }
    /// ```
    pub fn next_event(&self) -> Option<Arrival> {
        self.state.arrivals.pop()
    }

    /// The port this input reads.
    #[must_use]
    pub fn port(&self) -> PortId {
        self.port
    }

    /// The protocol the port was in when the input was opened, as [`Port::protocol`](crate::Port::protocol)
    /// reports it: `None` if none was agreed.
    #[must_use]
    pub fn protocol(&self) -> Option<Protocol> {
        self.protocol
    }

    /// The arrivals lost: the queue was full, or the system's data was unreadable or invalid.
    /// Cumulative, never reset on read. What arrives after the input is closed is not counted.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.state.losses()
    }

    /// Whether the input is closed: it was closed, the port is gone, delivery failed, or the
    /// client is closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.state.status.is_closed() || self.owner.core.is_closed()
    }

    /// Why delivery stopped, if it stopped on an error. The
    /// [`Builder::notify`](crate::Builder::notify) hook is called when it happens.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.state
            .status
            .error()
            .or_else(|| self.owner.core.status.error())
    }

    /// Releases the port and waits until it is released: when it returns, the system no longer
    /// holds the subscription. ALSA waits for the sequencer client to be let go, and WinMM for the
    /// driver to confirm the close, each for at most
    /// [`Builder::close_timeout`](crate::Builder::close_timeout) (WinMM for each of three steps:
    /// the callbacks that are running, the worker that gives buffers back, and the driver);
    /// Windows MIDI Services waits for nothing. The arrivals that are queued are dropped with the
    /// input.
    ///
    /// Do not call it from the [`Builder::notify`](crate::Builder::notify) hook: the release is
    /// made by the thread that calls the hook, or, on WinMM, waits for it.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if the port is not released at the bound, and [`Error::Os`] where the
    /// system refuses to close it.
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
