//! [`OutputConnection`]: MIDI to one port, whenever it is there.

use std::fmt;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_units::{Losses, Seconds};
use tutti_midi_os::{Error, Port, SavedPort};
use web_time::Instant;

use crate::ConnectionState;
use crate::connections::{OutputPorts, PortChoice, SendRoute};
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
/// let config = OutputConfig::port(&port);
/// # Some(config)
/// # }
/// ```
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct OutputConfig {
    /// The port to connect.
    ///
    /// The port with the saved [identity](SavedPort::identity) is the one. While there is none,
    /// no other takes its place, unless [`accepts_same_name`](Self::accepts_same_name) says so.
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux two equal devices have the same identity. One of them is connected, and if it
    /// cannot be opened, another is tried.
    pub port: SavedPort,
    /// Whether a port of the saved [name](SavedPort::name) takes the place of the saved port,
    /// while no port has its identity. It is `false` unless it is set.
    ///
    /// A system can give a device another identity, as when it is moved to another socket. With
    /// this, the one port of the saved name is opened: [`config`](OutputConnection::config) stays
    /// as it was set, and the port is the one that `Opened` carries. When the saved port is back,
    /// the other is closed as after [`set_config`](OutputConnection::set_config), and the saved one
    /// is opened.
    ///
    /// Of two or more ports of that name, with none of the saved identity, none is opened: the
    /// connection says `Missing`, its state is [`Lost`](crate::ConnectionState::Lost) with no
    /// error, and [`SavedPort::find`] gives those to choose from. A port that is open this way
    /// stays open when another of its name comes.
    #[cfg_attr(feature = "serde", serde(default))]
    pub accepts_same_name: bool,
    /// How much later than the time given to [`send_at`](OutputConnection::send_at) a packet
    /// goes to the port. It can be below zero, to send ahead of a device that is slow to sound; a
    /// time that is then in the past means now. It is zero unless it is set, and one that is not
    /// finite counts as zero.
    ///
    /// A change of it alone keeps the port open and its notes on. Packets still go in the order
    /// that they were sent in: after a change, none goes before the time of the latest one that
    /// was accepted before it, so for that long those sent with a lower offset go together.
    #[cfg_attr(feature = "serde", serde(default))]
    pub latency_offset: Seconds,
}

impl OutputConfig {
    /// Returns the config with an offset that is not finite replaced by zero.
    pub(crate) fn normalized(mut self) -> Self {
        let offset = Seconds::finite(self.latency_offset.get());
        self.latency_offset = offset.unwrap_or(Seconds::ZERO);
        self
    }

    /// Creates the configuration for one port: a [`Port`] of the list, or a [`SavedPort`] that
    /// was saved.
    ///
    /// [`OutputConfig`] has an example.
    #[must_use]
    pub fn port(port: impl Into<SavedPort>) -> Self {
        Self {
            port: port.into(),
            accepts_same_name: false,
            latency_offset: Seconds::ZERO,
        }
    }
}

impl PortChoice for OutputConfig {
    fn asks_for_another_port(&self, applied: &Self) -> bool {
        self.port != applied.port || (applied.accepts_same_name && !self.accepts_same_name)
    }
}

/// What happens on an [`OutputConnection`].
///
/// The port comes as `Opened` and goes as `Closed`, and can do so again and again. While it is not
/// there, it is [`Missing`](Self::Missing).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum OutputEvent {
    /// The port is open. [`send_at`](OutputConnection::send_at) reaches it from now on.
    ///
    /// A device that was unplugged may have forgotten its settings: this is the time to send them.
    /// The ends of the notes that were down when it went have been offered to it before this event,
    /// see [the connection](OutputConnection#notes-and-pedals).
    Opened(Port),
    /// The port was closed. Its device was unplugged, or it changed its version of MIDI and is
    /// opened again at once, or the connection [asks for another](OutputConnection::set_config).
    #[non_exhaustive]
    Closed {
        /// The port.
        port: Port,
        /// Why, if it was not unplugged but failed. It is tried again, unless the whole system
        /// failed.
        error: Option<Error>,
    },
    /// The port that the config names is not there. It is opened when it is back.
    ///
    /// With `accepts_same_name`, a port of the saved name counts as it while it is the only one
    /// of that name. Two or more count as missing, and
    /// [`SavedPort::find`] tells which they are.
    ///
    /// It comes once each time the connection starts to wait for a port that is not listed: at
    /// the start, when the system has listed its ports; after `set_config` to such a port; after
    /// the `Closed` of one that was unplugged; and when one that was not opened, or stopped
    /// working, is unplugged.
    /// [`state`](OutputConnection::state) is [`Lost`](crate::ConnectionState::Lost) with no error.
    Missing,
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
/// # Notes and pedals
///
/// The connection passes every packet on, in the version of MIDI that the port speaks (see
/// [`send_at`](Self::send_at)), and keeps which notes are on and which pedals are down. It ends
/// them itself when it is [released](Self::release) or dropped, and when its
/// function panics. After a port is gone, the ends are sent when it is opened again, before
/// [`OutputEvent::Opened`]. They come after everything that was sent before, also what is
/// scheduled for later, and nothing sent after them comes before them. They are in the version of
/// MIDI that the port speaks then, also if it has come back with the other one.
///
/// Ends that the port refuses are offered again until it takes them. While some wait,
/// [`send_at`](Self::send_at) offers them first, and is [`Full`](TrySendError::Full) if they are
/// still refused.
///
/// It keeps at most 1024 notes, which takes about 26 KiB for each connection. Connections that
/// share a port do not know of each other: each can end a note of the same key that another has on.
///
/// # Dropping
///
/// When it is dropped, its function is not called again. It ends its notes and pedals, and does
/// not wait for the port to take them: ends that the port refuses are offered for one more second.
///
/// What was sent before still comes out: the thread of [`Ports`](crate::Ports) closes a port that
/// no connection uses with [`Output::close`](tutti_midi_os::Output::close), which waits for the
/// scheduled packets. The drop itself does not wait for that.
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
/// use tutti_midi_connection::tutti_midi_os::SavedPort;
/// use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
/// use tutti_midi_connection::web_time::Instant;
/// use tutti_midi_connection::{OutputConfig, OutputEvent, Ports};
///
/// # fn play(ports: &Ports, saved: SavedPort) -> Result<(), Box<dyn std::error::Error>> {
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

    /// Asks for the port of `config` instead, and returns at once.
    ///
    /// For the same config, nothing happens: the port stays open, and its notes go on. For another
    /// port, the connection [ends](Self#notes-and-pedals) what it sent to the one it has, says
    /// [`Closed`](OutputEvent::Closed), and connects the new one as at the start. Ends that the old
    /// port refuses are offered to that port only, for one more second, and are then counted in
    /// [`losses`](Self::losses). Until the new port is open, [`send_at`](Self::send_at) is
    /// [`Disconnected`](TrySendError::Disconnected): nothing more goes to the old one.
    ///
    /// It can be called from the functions of connections, this one's too.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_connection::tutti_midi_os::Port;
    /// use tutti_midi_connection::{OutputConfig, OutputConnection};
    ///
    /// # fn choose(synth: &OutputConnection, picked: &Port) {
    /// synth.set_config(OutputConfig::port(picked));
    /// # }
    /// ```
    pub fn set_config(&self, config: OutputConfig) {
        self.route.cell.set_config(config.normalized());
        self.ports.connections.wake();
    }

    /// Opens the port of the config again, also if it is the one that is open or one that did not
    /// open, and returns at once.
    ///
    /// Call it when the user asks for it, such as with a "try again" button. A port that could not
    /// be opened is tried again by itself anyway, after a second and then at intervals that grow
    /// to eight, so for such a port this only saves the wait.
    ///
    /// The thread of [`Ports`](crate::Ports) does it. An open port is left: notes and pedals are
    /// ended as after [`set_config`](Self::set_config), it says [`Closed`](OutputEvent::Closed)
    /// with no error, and it is opened as at the start, with [`Opened`](OutputEvent::Opened). A
    /// port that another connection uses too stays open for that one: the system's port is closed
    /// only if nobody else uses it. One that did not open is tried now, the waits begin anew, and
    /// [`NotOpened`](OutputEvent::NotOpened) comes again if it fails again.
    ///
    /// [`state`](Self::state) reads [`Opening`](ConnectionState::Opening) from this call on, and
    /// [`send_at`](Self::send_at) is [`Disconnected`](TrySendError::Disconnected) until the port
    /// is open. Several calls before the thread gets to them are one. It does nothing once the
    /// connection has ended, nor while no port is there, so [`Missing`](OutputEvent::Missing) does
    /// not come a second time.
    ///
    /// It can be called from the functions of connections, this one's too.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn try_again(synth: &tutti_midi_connection::OutputConnection) {
    /// synth.reopen();
    /// # }
    /// ```
    pub fn reopen(&self) {
        self.route.cell.ask_to_reopen();
        self.ports.connections.wake();
    }

    /// Returns the config that was set last, which may not be applied yet.
    ///
    /// It can be called from the functions of connections, this one's too.
    #[must_use]
    pub fn config(&self) -> OutputConfig {
        self.route.cell.config()
    }

    /// Schedules `packets` to be sent to the port at `at`.
    ///
    /// The [`latency_offset`](OutputConfig::latency_offset) is added to `at`. A time that has
    /// passed means now. It does not wait for the destination, for a port that is
    /// being opened or closed, or for a function of the app. So it can be called from the functions
    /// of connections, such as to pass on what a keyboard plays.
    ///
    /// Do not call it from an audio callback, as it may take a short lock and allocate.
    ///
    /// A packet that the port does not take is left out, and counted in [`losses`](Self::losses).
    /// See [`Output`](tutti_midi_os::Output#what-a-port-takes).
    ///
    /// # The version of MIDI
    ///
    /// Notes and controllers can be given in MIDI 1.0 or MIDI 2.0, whichever the port speaks.
    /// Where the port agreed on the other one, they are translated (M2-104 Appendix D), and go at
    /// the same time, in the place of the packet given. All other packets go as given, and so does
    /// everything to a port that agreed on neither.
    ///
    /// To a port of MIDI 1.0, one MIDI 2.0 message can be several packets: a program with a bank is
    /// three, a registered or assignable controller four, and a note can have a High Resolution
    /// Velocity Prefix before it. Values lose the resolution that MIDI 1.0 lacks. MIDI 1.0 has no
    /// message for a per-note controller or pitch bend, a per-note management message, a relative
    /// controller, or a Control Change that MIDI 2.0 ignores (CC 0, 6, 32, 38 and 98 to 101). Such
    /// a packet is left out, and counted once in the `refused` of [`losses`](Self::losses) when the
    /// call is accepted.
    ///
    /// To a port of MIDI 2.0, MIDI 1.0 messages can make one message together: a Bank Select goes
    /// with the Program Change after it, and the select of a parameter number with its Data Entry.
    /// What is only kept for a later message sends nothing, and is no loss. A Data Entry MSB (CC 6)
    /// is sent at once, and a Data Entry LSB (CC 38) after it sends the value again with both.
    /// A Data Entry LSB that comes before its MSB waits for it, and is counted as `lost` if a reset
    /// (CC 121 or a System Reset) comes first. What was kept is forgotten when the port is opened
    /// again.
    ///
    /// # Errors
    ///
    /// Either error gives back every packet of the call, as it was given, and none is scheduled.
    /// Sent again, they are translated as they would have been.
    ///
    /// - [`TrySendError::Disconnected`] while the port is missing or, being a
    ///   [published](crate::VirtualPort) one, is being removed, after the connection has ended, and
    ///   after [`set_config`](Self::set_config) until the new port is open.
    /// - [`TrySendError::Full`] if the call cannot be taken whole, as in
    ///   [`Output::send_at`](tutti_midi_os::Output::send_at); if ends of notes wait that the port
    ///   still refuses; or if the call starts more notes than there is
    ///   [room to keep](Self#notes-and-pedals).
    ///
    /// A packet that is given back is not kept or sent by the connection, a Note Off neither.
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

    /// Gives up `refused`: packets that [`send_at`](Self::send_at) refused and that you do not
    /// send again. What they would have ended, the connection ends itself.
    ///
    /// It sends a Note Off for a note whose Note Off is among them, and for each note that an All
    /// Notes Off, All Sound Off, mode message or System Reset among them would have ended. For a
    /// pedal lift or Reset All Controllers it lifts the pedals that are down. Nothing else is
    /// ended, and a packet that ends nothing does nothing. A Note Off whose Note On comes before
    /// it in `refused` ends nothing, as neither was sent. A Note Off names a key, not one of the
    /// notes struck on it: of a key struck twice, one note is ended.
    ///
    /// The ends go at once if the port takes them. Else they wait as those of
    /// [`release`](Self::release) do: they are offered again until it takes them, before anything
    /// that `send_at` sends, which is [`Full`](TrySendError::Full) until then, and while the port
    /// is missing they wait for it. It does not block, and can be called from the functions of
    /// connections.
    ///
    /// Call it only for what you drop. If you give up a Note Off and also send it again, its end
    /// goes out twice, and the second can stop the next note of that key.
    ///
    /// A packet that gives the connection nothing more to end is counted in
    /// [`losses`](Self::losses). One whose end the connection takes over is not, unless that end
    /// is given up too.
    ///
    /// # Examples
    ///
    /// Drop what a full port refuses, without leaving a note on:
    ///
    /// ```no_run
    /// use std::sync::mpsc::TrySendError;
    /// # use tutti_midi_connection::OutputConnection;
    /// # use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
    /// use tutti_midi_connection::web_time::Instant;
    ///
    /// # fn play(synth: &OutputConnection, packets: &[Ump]) {
    /// if let Err(TrySendError::Full(refused)) = synth.send_at(Instant::now(), packets) {
    ///     synth.give_up(&refused);
    /// }
    /// # }
    /// ```
    pub fn give_up(&self, refused: &[Ump]) {
        self.route.give_up(&self.ports.connections, refused);
    }

    /// Ends every note and lifts the pedals that are down: what sent them is gone, or plays no
    /// more.
    ///
    /// Each Note On that went out and has no Note Off yet gets one of its own, so a key struck
    /// twice gets two. Then the damper, the sostenuto and
    /// Hold 2 are lifted where they are down. Other controllers and the pitch wheel stay where they
    /// are.
    ///
    /// The ends are sent after everything that was sent before. What the port refuses is offered
    /// again, and while the port is missing, they wait for it. It does not wait, and can be called
    /// from the functions of connections, as [`send_at`](Self::send_at).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use tutti_midi_connection::OutputConnection;
    /// # fn stop(synth: &OutputConnection) {
    /// synth.release();
    /// # }
    /// ```
    pub fn release(&self) {
        self.route.release(&self.ports.connections);
    }

    /// Returns the port, if it is open now.
    #[must_use]
    pub fn open_port(&self) -> Option<Port> {
        self.route.cell.open_ports().into_iter().next()
    }

    /// Returns the ports that could not be opened, and why.
    ///
    /// There is more than one only for equal devices. They are tried again, unless one of them is
    /// open instead.
    #[must_use]
    pub fn ports_not_opened(&self) -> Vec<(Port, Error)> {
        self.route.cell.ports_not_opened()
    }

    /// Returns how many packets were accepted and then not sent, or
    /// [given up](Self::give_up) with nothing to end, since the connection was made.
    ///
    /// It counts the ends of notes that were given up as the connection ended, and
    /// [`Output::unsent`](tutti_midi_os::Output::unsent) from when the connection knew
    /// the port. Connections that share a port cannot be told apart: each counts what all of them
    /// lost on it. What has no form in the port's version of MIDI, as
    /// [`send_at`](Self::send_at) says, is counted by the connection that sent it alone.
    ///
    /// Packets that still waited for a port when it was unplugged, failed or was closed may not be
    /// counted.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.route.losses()
    }

    /// Returns where the connection is now.
    #[must_use]
    pub fn state(&self) -> ConnectionState {
        self.route.cell.state()
    }

    /// Returns why the connection has ended, or `None` while it goes on.
    ///
    /// The MIDI system can fail, and the connection's function can panic. A port that is missing or
    /// could not be opened does not end the connection.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.route.cell.error()
    }
}

impl Drop for OutputConnection {
    fn drop(&mut self) {
        self.ports
            .connections
            .remove_connection::<OutputPorts>(self.id, &self.route.cell);
    }
}

impl fmt::Debug for OutputConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutputConnection")
            .field("open_port", &self.open_port())
            .finish_non_exhaustive()
    }
}
