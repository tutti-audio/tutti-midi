//! [`Input`]: a port opened for reading.

use std::sync::Arc;

use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;

use crate::client::{Owner, Status};
use crate::queue::Queue;
use crate::{Arrival, Error, PortHandle, backend};

/// What an input and its thread share: the arrivals, and whether it is closed.
#[derive(Debug)]
pub(crate) struct InputState {
    pub(crate) port: PortHandle,
    pub(crate) protocol: Protocol,
    pub(crate) arrivals: Queue<Arrival>,
    pub(crate) status: Arc<Status>,
}

impl InputState {
    /// The state of an input of `port`, in `protocol`; `status` is shared with the output half
    /// of a [`Published`](crate::Published).
    pub(crate) fn new(
        port: PortHandle,
        protocol: Protocol,
        capacity: usize,
        status: Arc<Status>,
    ) -> Self {
        Self {
            port,
            protocol,
            arrivals: Queue::new(capacity),
            status,
        }
    }
}

/// A port opened for input: the packets the port sends arrive here as [`Arrival`]s.
///
/// [`Client::open_input`](crate::Client::open_input) opens one. The crate's thread reads the port
/// and queues what arrives; [`next_event`](Self::next_event) takes it, oldest first, and never
/// waits. [`Builder::notify`](crate::Builder::notify) says when something may be waiting. If
/// arrivals come faster than they are read, the excess is discarded and counted in
/// [`losses`](Self::losses).
///
/// A MIDI 1.0 source arrives as MIDI 1.0 UMP (message types 0x1, 0x2 and 0x3; a byte stream is on
/// Group 1). Nothing is converted to MIDI 2.0 here.
///
/// # Closing and dropping
///
/// [`close`](Self::close) releases the port and returns the result of the release. Dropping the
/// input does the same without a result, and never waits. The handle keeps the client's state, so
/// it outlives the [`Client`](crate::Client) value; the client's thread stops when the last of
/// them is gone.
///
/// # Thread safety
///
/// `Input` is `Send` and `Sync`.
///
/// # Examples
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let client = tutti_midi_os::Client::open()?;
/// # std::thread::sleep(std::time::Duration::from_millis(200));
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
    backend: backend::Input,
}

impl Input {
    pub(crate) fn new(owner: Arc<Owner>, state: Arc<InputState>, backend: backend::Input) -> Self {
        Self {
            owner,
            state,
            backend,
        }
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
    pub fn port(&self) -> PortHandle {
        self.state.port
    }

    /// The protocol the arrivals are in.
    #[must_use]
    pub fn protocol(&self) -> Protocol {
        self.state.protocol
    }

    /// The arrivals lost: the queue was full, or the system's data was unreadable or invalid.
    /// Cumulative, never reset on read.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.state.arrivals.losses()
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

    /// Releases the port and returns the result of the release: the arrivals that are queued
    /// are dropped with the input.
    ///
    /// # Errors
    ///
    /// The system's error, as [`Error::Os`], where the release fails.
    pub fn close(self) -> Result<(), Error> {
        self.backend.close()
    }
}
