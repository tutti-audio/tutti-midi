//! [`VirtualPort`]: a port that the program makes, for other programs to use.

use std::fmt;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Error, VirtualEndpoint};
use web_time::Instant;

use crate::ConnectionState;
use crate::connections::{Connections, VirtualRoute};
use crate::ports::MidiSystem;

/// What happens on a [`VirtualPort`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum VirtualPortEvent {
    /// Another program sent this to the port.
    #[non_exhaustive]
    Received {
        /// When it arrived.
        at: Instant,
        /// What it sent, in the [protocol](VirtualPort::protocol) of the port.
        packet: Ump,
    },
    /// Packets that another program sent did not reach the function, because more came than there
    /// is room to keep, or the port does not take them.
    #[non_exhaustive]
    PacketsLost {
        /// Those lost since the event before.
        losses: Losses,
    },
    /// The port failed, or the MIDI system did. Nothing comes after this.
    Ended(Error),
}

/// A MIDI port of this program, which other programs see and connect to, from
/// [`Ports::publish`](crate::Ports::publish).
///
/// It both receives and sends: the function given to `publish` gets what other programs send, and
/// [`sender`](Self::sender) sends to those that read it. The program does not find it in its own
/// [list](crate::Ports::list).
///
/// It is the app's: nothing is plugged in again, and its `Endpoint` cannot be changed. After it
/// has ended, drop it and publish again.
///
/// Who reads it can come and go, and nothing says so. What was sent to one that has left has
/// nobody to end its notes at, and notes that it sent and did not end are the instrument's matter.
///
/// # Notes and pedals
///
/// The port keeps which notes its senders have on and which pedals are down, as an
/// [`OutputConnection`](crate::OutputConnection#notes-and-pedals) does, and ends them when it is
/// closed or dropped, when its function panics, and at [`VirtualPortSender::release`].
///
/// # Dropping
///
/// Closing or dropping it blocks. It ends its notes and pedals, offering what is refused for up to
/// a second, then waits for what is scheduled, at most
/// [`Builder::close_timeout`](tutti_midi_os::Builder::close_timeout), and removes the port. Its
/// function is not called after that, nor from inside the call.
///
/// In a function of a connection it does not wait to offer what is refused: those ends are counted
/// in [`VirtualPortSender::losses`].
///
/// # Threads
///
/// It belongs to the main thread, which published it, and cannot leave it:
///
/// ```compile_fail
/// fn send<T: Send>() {}
/// send::<tutti_midi_connection::VirtualPort>();
/// ```
///
/// [`VirtualPortSender`] is for the other threads.
#[must_use = "the port is removed when it is dropped"]
pub struct VirtualPort {
    /// Empty once it is closed.
    endpoint: Option<VirtualEndpoint>,
    route: Arc<VirtualRoute>,
    ports: Arc<MidiSystem>,
}

impl VirtualPort {
    pub(crate) fn new(
        endpoint: VirtualEndpoint,
        route: Arc<VirtualRoute>,
        ports: Arc<MidiSystem>,
    ) -> Self {
        Self {
            endpoint: Some(endpoint),
            route,
            ports,
        }
    }

    fn endpoint(&self) -> &VirtualEndpoint {
        self.endpoint.as_ref().expect("it is taken only by a close")
    }

    /// Returns what sends to those that read the port, from any thread.
    ///
    /// # Examples
    ///
    /// See the example of [`Ports::publish`](crate::Ports::publish).
    #[must_use]
    pub fn sender(&self) -> VirtualPortSender {
        VirtualPortSender {
            route: Arc::clone(&self.route),
            connections: Arc::clone(&self.ports.connections),
        }
    }

    /// Returns [`Running`](ConnectionState::Running), or
    /// [`Ended`](ConnectionState::Ended) with why.
    #[must_use]
    pub fn state(&self) -> ConnectionState {
        match self.route.error() {
            Some(error) => ConnectionState::Ended(error),
            None => ConnectionState::Running,
        }
    }

    /// Returns why the port has ended, or `None` while it goes on.
    ///
    /// The port or the MIDI system can fail, and the function can panic.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.route.error()
    }

    /// Returns how many packets that other programs sent were lost. What was sent and lost is in
    /// [`VirtualPortSender::losses`].
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.endpoint().losses()
    }

    /// Returns the version of MIDI that the port speaks, which is that of its `Endpoint`.
    #[must_use]
    pub fn protocol(&self) -> Protocol {
        self.endpoint().protocol()
    }

    /// Removes the port, as a drop does, and says what went wrong.
    ///
    /// # Errors
    ///
    /// As [`VirtualEndpoint::close`]: [`Error::TimedOut`] if what was scheduled was not sent in
    /// time, and [`Error::Os`] if the system refuses.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn stop(port: tutti_midi_connection::VirtualPort) {
    /// if let Err(error) = port.close() {
    ///     println!("{error}");
    /// }
    /// # }
    /// ```
    pub fn close(mut self) -> Result<(), Error> {
        self.close_port()
    }

    fn close_port(&mut self) -> Result<(), Error> {
        let Some(endpoint) = self.endpoint.take() else {
            return Ok(());
        };
        let connections = &self.ports.connections;
        connections.remove_virtual_port(&self.route);
        self.route.close(connections, endpoint)
    }
}

impl Drop for VirtualPort {
    fn drop(&mut self) {
        // There is nobody left to tell: `close` is for who wants to know.
        let _ = self.close_port();
    }
}

impl fmt::Debug for VirtualPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VirtualPort")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

/// Sends to those that read a [`VirtualPort`], from any thread.
///
/// Its calls are those of an [`OutputConnection`](crate::OutputConnection) that have a meaning
/// here. Once the port is closed, dropped or ended, nothing more goes to it. A sender does not
/// keep the port.
#[derive(Clone)]
pub struct VirtualPortSender {
    route: Arc<VirtualRoute>,
    connections: Arc<Connections>,
}

impl VirtualPortSender {
    /// Schedules `packets` to be sent at `at`. A time that has passed means now.
    ///
    /// It does not wait, and can be called from the functions of connections and of virtual
    /// ports. Do not call it from an audio callback, as it may take a short lock and allocate.
    ///
    /// A packet that the port's version of MIDI does not take is left out, and counted in
    /// [`losses`](Self::losses).
    ///
    /// # Errors
    ///
    /// Either error gives back every packet of the call, and none is scheduled:
    ///
    /// - [`TrySendError::Disconnected`] once the port is closed, dropped or ended.
    /// - [`TrySendError::Full`] as
    ///   [`OutputConnection::send_at`](crate::OutputConnection::send_at) is.
    pub fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<Vec<Ump>>> {
        self.route.send_at(&self.connections, at, packets)
    }

    /// Gives up `refused`, as
    /// [`OutputConnection::give_up`](crate::OutputConnection::give_up) does: what they would have
    /// ended, the port ends itself. Once the port is closed or ended, they are only counted in
    /// [`losses`](Self::losses).
    pub fn give_up(&self, refused: &[Ump]) {
        self.route.give_up(&self.connections, refused);
    }

    /// Ends every note and lifts the pedals that are down, as
    /// [`OutputConnection::release`](crate::OutputConnection::release) does.
    pub fn release(&self) {
        self.route.release(&self.connections);
    }

    /// Returns how many packets were accepted and then not sent, or
    /// [given up](Self::give_up) with nothing to end, with the ends of notes that could not be
    /// sent.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.route.losses()
    }

    /// Returns [`Running`](ConnectionState::Running), or
    /// [`Ended`](ConnectionState::Ended) with why. A port that was closed or dropped is `Running`
    /// to its senders, unless it had ended: [`send_at`](Self::send_at) says that it is gone.
    #[must_use]
    pub fn state(&self) -> ConnectionState {
        match self.route.error() {
            Some(error) => ConnectionState::Ended(error),
            None => ConnectionState::Running,
        }
    }

    /// Returns why the port has ended, or `None`. See [`VirtualPort::error`].
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.route.error()
    }
}

impl fmt::Debug for VirtualPortSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VirtualPortSender").finish_non_exhaustive()
    }
}
