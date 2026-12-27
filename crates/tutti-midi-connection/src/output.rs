//! [`OutputConnection`]: MIDI to one port, whenever it is there.

use std::fmt;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Error, OsPortIdentity, Port};
use web_time::Instant;

use crate::connections::{ConnectionEntry, OutputPorts, SendRoute};
use crate::ports::MidiSystem;

/// Which port [`Ports::connect_output`](crate::Ports::connect_output) connects.
///
/// There is no default, and no way to send to all ports. Among them are synthesizers that the user
/// did not choose, and on Linux the system's "Midi Through" port.
///
/// # Examples
///
/// Take the first port whose name the app knows:
///
/// ```no_run
/// use tutti_midi_connection::{OutputConfig, Ports};
///
/// # fn choose(ports: &Ports) -> Option<OutputConfig> {
/// let mut list = ports.list().into_iter();
/// let port = list.find(|port| port.direction.is_output() && port.name.contains("Synth"))?;
/// // Save this configuration in the settings of the app.
/// let config = OutputConfig::port(port.identity);
/// # Some(config)
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct OutputConfig {
    /// The port to connect.
    ///
    /// No other one takes its place while it is missing.
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux two equal devices have the same identity. One of them is connected, and if it
    /// cannot be opened, another is tried.
    pub port: OsPortIdentity,
}

impl OutputConfig {
    /// Creates the configuration for one port. Its [identity](Port::identity) can be saved.
    ///
    /// [`OutputConfig`] has an example.
    #[must_use]
    pub const fn port(identity: OsPortIdentity) -> Self {
        Self { port: identity }
    }
}

/// What happens on an [`OutputConnection`].
///
/// The port comes as `Opened` and goes as `Closed`, and can do so again and again.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum OutputEvent {
    /// The port is open. [`send_at`](OutputConnection::send_at) reaches it from now on.
    ///
    /// A device that was unplugged may have forgotten its settings, and the ends of notes that were
    /// down have not reached it: this is the time to send them.
    Opened(Port),
    /// The port was closed. Its device was unplugged, or it changed its version of MIDI and is
    /// opened again at once.
    #[non_exhaustive]
    Closed {
        /// The port.
        port: Port,
        /// Why, if it was not unplugged but failed. It is tried again, unless the whole system
        /// failed.
        error: Option<Error>,
    },
    /// The port could not be opened, such as one that another program has to itself.
    ///
    /// It is tried again, at first after a second and then less often. This event does not come
    /// again until it has been open.
    #[non_exhaustive]
    NotOpened {
        /// The port.
        port: Port,
        /// Why.
        error: Error,
    },
    /// The MIDI system failed. A `Closed` came before if the port was open, and nothing comes after
    /// this.
    Ended(Error),
}

/// A connection to the MIDI port that an [`OutputConfig`] names, to send to it.
///
/// [`Ports::connect_output`](crate::Ports::connect_output) makes one. It can be shared between
/// threads.
///
/// # Dropping
///
/// When it is dropped, its function is not called again. What was sent before still comes out: the
/// thread of [`Ports`](crate::Ports) closes a port that no connection uses with
/// [`Output::close`](tutti_midi_os::Output::close), which waits for the scheduled packets. The drop
/// itself does not wait for that.
///
/// Closing a port waits at most
/// [`Builder::close_timeout`](tutti_midi_os::Builder::close_timeout), 5 seconds unless set. Packets
/// due later than that are lost. Ports are closed one after another on one thread, and
/// meanwhile no other port is opened or closed.
///
/// Dropping the last connection and `Ports` waits for at most a second. A program that ends right
/// after that loses what is not sent by then.
///
/// # Examples
///
/// Play middle C for half a second, on a port that may not be there yet:
///
/// ```no_run
/// use std::sync::mpsc;
/// use std::time::Duration;
/// use tutti_midi_connection::tutti_midi_os::OsPortIdentity;
/// use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
/// use tutti_midi_connection::web_time::Instant;
/// use tutti_midi_connection::{OutputConfig, OutputEvent, Ports};
///
/// # fn play(ports: &Ports, saved: OsPortIdentity) -> Result<(), Box<dyn std::error::Error>> {
/// let (opened, openings) = mpsc::channel();
/// let synth = ports.connect_output(OutputConfig::port(saved), move |event| {
///     if matches!(event, OutputEvent::Opened(_)) {
///         let _ = opened.send(());
///     }
/// });
/// openings.recv_timeout(Duration::from_secs(2))?;
///
/// // MIDI 1.0 Note On and Note Off for key 60 on the first channel.
/// let note_on = Ump::masked([0x2090_3C64, 0, 0, 0]);
/// let note_off = Ump::masked([0x2080_3C00, 0, 0, 0]);
/// let now = Instant::now();
/// synth.send_at(now, &[note_on])?;
/// synth.send_at(now + Duration::from_millis(500), &[note_off])?;
/// // The Note Off still comes out.
/// drop(synth);
/// # Ok(())
/// # }
/// ```
#[must_use = "the port is closed when it is dropped"]
pub struct OutputConnection {
    ports: Arc<MidiSystem>,
    id: u64,
    route: Arc<SendRoute>,
}

impl OutputConnection {
    pub(crate) const fn new(ports: Arc<MidiSystem>, id: u64, route: Arc<SendRoute>) -> Self {
        Self { ports, id, route }
    }

    fn read<R>(&self, read: impl FnOnce(&ConnectionEntry<OutputPorts>) -> R) -> R {
        self.ports.connections.read_connection(self.id, read)
    }

    /// Schedules `packets` to be sent to the port at `at`.
    ///
    /// A time that has passed means now. It does not wait for the destination, for a port that is
    /// being opened or closed, or for a function of the app. So it can be called from the functions
    /// of connections, such as to pass on what a keyboard plays.
    ///
    /// Do not call it from an audio callback, as it may take a short lock and allocate.
    ///
    /// A packet that the port's version of MIDI does not take is left out, and counted in
    /// [`losses`](Self::losses). See [`Output`](tutti_midi_os::Output#what-a-port-takes).
    ///
    /// # Errors
    ///
    /// Either error gives back every packet of the call, and none is scheduled:
    ///
    /// - [`TrySendError::Disconnected`] while the port is missing, and after the connection has
    ///   ended.
    /// - [`TrySendError::Full`] if the call cannot be taken whole, as in
    ///   [`Output::send_at`](tutti_midi_os::Output::send_at).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::sync::mpsc::TrySendError;
    /// use tutti_midi_connection::OutputConnection;
    /// use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
    /// use tutti_midi_connection::web_time::Instant;
    ///
    /// # fn demo(synth: &OutputConnection) {
    /// let note_off = Ump::masked([0x2080_3C00, 0, 0, 0]);
    /// match synth.send_at(Instant::now(), &[note_off]) {
    ///     Ok(()) => {}
    ///     Err(TrySendError::Disconnected(_)) => println!("the synthesizer is not there"),
    ///     Err(TrySendError::Full(packets)) => println!("{} packets refused", packets.len()),
    /// }
    /// # }
    /// ```
    pub fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<Vec<Ump>>> {
        self.route.send_at(&self.ports.connections, at, packets)
    }

    /// Returns the port, if it is open now.
    #[must_use]
    pub fn open_port(&self) -> Option<Port> {
        self.read(|entry| entry.open_ports.first().map(|open| open.port.clone()))
    }

    /// Returns the ports that could not be opened, and why.
    ///
    /// There is more than one only for equal devices. They are tried again, unless one of them is
    /// open instead.
    #[must_use]
    pub fn ports_not_opened(&self) -> Vec<(Port, Error)> {
        self.read(|entry| entry.ports_not_opened.clone())
    }

    /// Returns how many packets were accepted and then not sent, since the connection was made.
    ///
    /// It counts [`Output::unsent`](tutti_midi_os::Output::unsent) from when the connection knew
    /// the port. Connections that share a port cannot be told apart: each counts what all of them
    /// lost on it.
    ///
    /// Packets that still waited for a port when it was unplugged, failed or was closed may not be
    /// counted.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.route.losses()
    }

    /// Returns why the connection has ended, or `None` while it goes on.
    ///
    /// The MIDI system can fail, and the connection's function can panic. A port that is missing or
    /// could not be opened does not end the connection.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.read(|entry| entry.error.clone())
    }
}

impl Drop for OutputConnection {
    fn drop(&mut self) {
        self.ports
            .connections
            .remove_connection::<OutputPorts>(self.id);
    }
}

impl fmt::Debug for OutputConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutputConnection")
            .field("open_port", &self.open_port())
            .finish_non_exhaustive()
    }
}
