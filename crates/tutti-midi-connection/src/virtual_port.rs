//! [`VirtualPort`]: a port that the program makes, for other programs to use.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Error, Port, SavedPort, VirtualEndpoint};

use crate::ConnectionState;
use crate::connections::call_without_functions;
use crate::ports::MidiSystem;

/// The names of the ports that this program has published and not yet removed.
static PUBLISHED_NAMES: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn published_names() -> MutexGuard<'static, BTreeSet<String>> {
    PUBLISHED_NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The name of one published port, which no other can have until this is dropped.
pub(crate) struct ReservedPortName(String);

impl ReservedPortName {
    pub(crate) fn new(name: &str) -> Result<Self, Error> {
        if published_names().insert(name.to_owned()) {
            Ok(Self(name.to_owned()))
        } else {
            Err(Error::NameInUse(name.to_owned()))
        }
    }
}

impl Drop for ReservedPortName {
    fn drop(&mut self) {
        published_names().remove(&self.0);
    }
}

/// A MIDI port of this program, which other programs see and connect to, from
/// [`Ports::publish`](crate::Ports::publish).
///
/// The app keeps it: the port is there for as long as this is. To send to those that read it, and
/// to receive what they send, connect to it as to any port, with
/// [`OutputConfig::port`](crate::OutputConfig::port) and
/// [`InputConfig::port`](crate::InputConfig::port).
///
/// Those connections must be of the `Ports` that published it. It is not in
/// [`Ports::list`](crate::Ports::list), and an input that asks for all ports leaves it out, so
/// that a program does not hear itself by chance.
///
/// Who reads it can come and go, and nothing says so. What was sent to one that has left has
/// nobody to end its notes at.
///
/// # Examples
///
/// What a keyboard program sends to "My Synth" is printed, and a note goes to whoever reads it:
///
/// ```no_run
/// use tutti_midi_connection::tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
/// use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
/// use tutti_midi_connection::tutti_midi_os::tutti_ump::discovery::{
///     Capabilities, Endpoint, Protocols,
/// };
/// use tutti_midi_connection::tutti_midi_os::tutti_ump::midi1::device_inquiry::IdentityReply;
/// use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::{EndpointName, Protocol};
/// use tutti_midi_connection::web_time::Instant;
/// use tutti_midi_connection::{
///     InputConfig, InputEvent, OutputConfig, OutputEvent, Ports,
/// };
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let main = MainThreadMarker::new().expect("called on the main thread");
/// // Who makes it. This one is free software: a product that is sold needs its maker's own
/// // System Exclusive id (M2-101 Appendix D).
/// let endpoint = Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi2)
///     .identity(IdentityReply::MIDI2_NON_COMMERCIAL)
///     .name(EndpointName::new("My Synth")?)
///     .build()?;
/// let ports = Ports::open()?;
/// let port = ports.publish(main, &endpoint)?;
///
/// let from_others = ports.connect_input(InputConfig::port(&port), |event| {
///     if let InputEvent::Received { packet, .. } = event {
///         println!("{packet:?}");
///     }
/// });
/// let (opened, openings) = std::sync::mpsc::channel();
/// let to_others = ports.connect_output(OutputConfig::port(&port), move |event| {
///     if let OutputEvent::Opened(_) = event {
///         let _ = opened.send(());
///     }
/// });
/// openings.recv()?;
/// // Middle C.
/// to_others.send_at(Instant::now(), &[Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0])])?;
///
/// // Ends the note, and removes the port. The two connections then wait for it.
/// port.close()?;
/// # drop((from_others, to_others));
/// # Ok(())
/// # }
/// ```
///
/// # Where there is none
///
/// Windows and web pages make no virtual port, and [`publish`](crate::Ports::publish) answers
/// [`Error::Unsupported`]. A program that goes on without the port there says so:
///
/// ```no_run
/// # use tutti_midi_connection::tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
/// # use tutti_midi_connection::tutti_midi_os::tutti_ump::discovery::Endpoint;
/// use tutti_midi_connection::Ports;
/// use tutti_midi_connection::tutti_midi_os::Error;
///
/// # fn publish(ports: &Ports, main: MainThreadMarker, endpoint: &Endpoint) -> Result<(), Error> {
/// let port = match ports.publish(main, endpoint) {
///     Ok(port) => Some(port),
///     Err(Error::Unsupported(_)) => None,
///     Err(error) => return Err(error),
/// };
/// # Ok(())
/// # }
/// ```
///
/// # Connections that wait for it
///
/// A config that names the port can be saved and loaded as any other. It finds the port by its
/// name, also in a later run of the program.
///
/// While there is no such port, its connection is
/// [`Lost`](ConnectionState::Lost), as for a device that is unplugged. It opens when a port of
/// that name is published.
///
/// # Passing on what arrives
///
/// An input of this port whose function sends to an output of it gives the others back what they
/// send, which is what "MIDI thru" does. Nothing loops inside the program: what the port sends
/// does not arrive at it.
///
/// A program that also passes on what it gets, or a patchbay of the system that connects the port
/// back to itself, makes a loop that nothing here can see. The same holds for two published
/// ports connected both ways.
///
/// # Notes and pedals
///
/// Each output connection ends the notes that it sent, as with a
/// [device](crate::OutputConnection#notes-and-pedals). Closing or dropping the port ends them too,
/// before the port goes.
///
/// A port that has [ended](Self::state) by itself takes no more ends. As for a device that is
/// unplugged, they wait, and are sent when the port is published again.
///
/// # Dropping
///
/// Closing or dropping it blocks. It waits until the ends of notes are sent, offering what is
/// refused for up to a second, and until the connections have left the port. It then waits for
/// what is scheduled, at most
/// [`Builder::close_timeout`](tutti_midi_os::Builder::close_timeout).
///
/// Ends that are still refused then are counted in the
/// [`losses`](crate::OutputConnection::losses) of their connection.
///
/// As dropping a connection does, it first waits for a running function of an output connection
/// to return. It waits at most half a second longer than the ends are offered for the function of
/// an input connection, and then removes the port all the same.
///
/// Inside a function of a connection it waits neither for the ends of notes nor for the
/// connections, only for what is scheduled. The ends may then not be sent, so close the port
/// elsewhere.
///
/// The connections are told on the thread of `Ports`, never from inside the call. Arrivals that
/// no input connection is there to get are thrown away.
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
/// The connections to it are what other threads use.
#[must_use = "the port is removed when it is dropped"]
pub struct VirtualPort {
    /// Empty once it is closed.
    endpoint: Option<VirtualEndpoint>,
    /// What the connections see.
    port: Port,
    ports: Arc<MidiSystem>,
    /// Dropped last, so that the name is free once the port is gone.
    _reserved_name: ReservedPortName,
}

impl VirtualPort {
    pub(crate) fn new(
        endpoint: VirtualEndpoint,
        port: Port,
        ports: Arc<MidiSystem>,
        name: ReservedPortName,
    ) -> Self {
        Self {
            endpoint: Some(endpoint),
            port,
            ports,
            _reserved_name: name,
        }
    }

    fn endpoint(&self) -> &VirtualEndpoint {
        self.endpoint.as_ref().expect("it is taken only by a close")
    }

    /// Returns [`Running`](ConnectionState::Running), or [`Ended`](ConnectionState::Ended) with
    /// why.
    ///
    /// An ended port stays ended: drop it and publish again. The connections to it wait for that.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use tutti_midi_connection::{ConnectionState, VirtualPort};
    /// # fn check(port: &VirtualPort) {
    /// if let ConnectionState::Ended(error) = port.state() {
    ///     println!("the port is gone: {error}");
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn state(&self) -> ConnectionState {
        self.error()
            .map_or(ConnectionState::Running, ConnectionState::Ended)
    }

    /// Returns why the port has ended, or `None` while it goes on.
    ///
    /// The system can close the port, and it or the MIDI system can fail.
    ///
    /// # Examples
    ///
    /// See [`state`](Self::state).
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        let receiver = self.endpoint().receiver();
        let sender = self.endpoint().sender();
        let is_closed = receiver.is_closed() || sender.is_closed();
        let error = receiver.error().or_else(|| sender.error());
        error.or_else(|| is_closed.then_some(Error::Closed))
    }

    /// Returns how many packets that other programs sent did not arrive, because more came than
    /// there is room to keep, or the port does not take them.
    ///
    /// An input connection is told of those lost while it is connected, and counts them in
    /// [`InputConnection::losses`](crate::InputConnection::losses).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn check(port: &tutti_midi_connection::VirtualPort) {
    /// println!("{} packets lost", port.losses().lost);
    /// # }
    /// ```
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.endpoint().losses()
    }

    /// Returns the version of MIDI that the port speaks, which is that of its `Endpoint`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::Protocol;
    ///
    /// # fn check(port: &tutti_midi_connection::VirtualPort) {
    /// if port.protocol() == Protocol::Midi1 {
    ///     println!("what is sent to it is translated to MIDI 1.0");
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn protocol(&self) -> Protocol {
        self.endpoint().protocol()
    }

    /// Removes the port, as a drop does, and says what went wrong.
    ///
    /// It blocks: see [Dropping](Self#dropping).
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
        self.ports.connections.remove_published_port(&self.port);
        call_without_functions(|| endpoint.close())
    }
}

/// Saves a published port, so that a connection can be made to it: by its
/// [name](tutti_midi_os::OsPortIdentity::Published).
impl From<&VirtualPort> for SavedPort {
    fn from(port: &VirtualPort) -> Self {
        Self::from(&port.port)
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
