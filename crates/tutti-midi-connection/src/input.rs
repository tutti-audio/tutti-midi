//! [`InputConnection`]: MIDI from whichever ports there are.

use std::fmt;
use std::sync::Arc;

use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_units::{Losses, Seconds};
use tutti_midi_os::{Error, Port, PortId, SavedPort};
use web_time::Instant;

use crate::ConnectionState;
use crate::connections::{ConnectionCell, InputPorts, PortChoice};
use crate::ports::MidiSystem;

/// Which ports [`Ports::connect_input`](crate::Ports::connect_input) connects.
///
/// The default is every port that sends to the computer, also those that are plugged in later. It
/// leaves out the ports that the program [publishes](crate::Ports::publish): name one to hear it.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
#[non_exhaustive]
pub struct InputConfig {
    /// The one port to connect, or `None` for all of them.
    ///
    /// The port with the saved [identity](SavedPort::identity) is the one. While there is none,
    /// no other takes its place, unless [`accepts_same_name`](Self::accepts_same_name) says so.
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux two equal devices have the same identity. One of them is connected, and if it
    /// cannot be opened, another is tried.
    pub port: Option<SavedPort>,
    /// Whether a port of the saved [name](SavedPort::name) takes the place of the saved port,
    /// while no port has its identity. It is `false` unless it is set.
    ///
    /// A system can give a device another identity, as when it is moved to another socket. With
    /// this, the one port of the saved name is opened: [`config`](InputConnection::config) stays as
    /// it was set, and the port is the one that `Opened` carries. When the saved port is back, the
    /// other is closed as after [`set_config`](InputConnection::set_config), and the saved one is
    /// opened.
    ///
    /// Of two or more ports of that name, with none of the saved identity, none is opened: the
    /// connection says `Missing`, its state is [`Lost`](crate::ConnectionState::Lost) with no
    /// error, and [`SavedPort::find`] gives those to choose from. A port that is open this way
    /// stays open when another of its name comes.
    pub accepts_same_name: bool,
    /// How much earlier than it came a packet is said to have [arrived](InputEvent::Received):
    /// the time that the device and the system take to deliver it. It can be below zero. It is
    /// zero unless it is set, and one that is not finite counts as zero.
    ///
    /// A change of it alone keeps the ports open, and is that of what is given to the function
    /// after `set_config`.
    pub latency_offset: Seconds,
}

impl InputConfig {
    /// Returns the config with an offset that is not finite replaced by zero.
    pub(crate) fn normalized(mut self) -> Self {
        let offset = Seconds::finite(self.latency_offset.get());
        self.latency_offset = offset.unwrap_or(Seconds::ZERO);
        self
    }

    /// Creates the configuration for one port: a [`Port`] of the list, or a [`SavedPort`] that
    /// was saved.
    ///
    /// [`Ports`](crate::Ports) has an example.
    #[must_use]
    pub fn port(port: impl Into<SavedPort>) -> Self {
        Self {
            port: Some(port.into()),
            accepts_same_name: false,
            latency_offset: Seconds::ZERO,
        }
    }
}

impl PortChoice for InputConfig {
    fn asks_for_another_port(&self, applied: &Self) -> bool {
        self.port != applied.port || (applied.accepts_same_name && !self.accepts_same_name)
    }
}

/// What happens on an [`InputConnection`].
///
/// For each port they come in order: `Opened`, then what it sends, then `Closed`. A connection that
/// names a port also says when it is [`Missing`](Self::Missing).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum InputEvent {
    /// A port is open. What it sends comes from now on.
    Opened(Port),
    /// A port sent this.
    #[non_exhaustive]
    Received {
        /// The port.
        port: PortId,
        /// What it sent, in the port's version of MIDI.
        packet: Ump,
        /// When it arrived, less the [`latency_offset`](InputConfig::latency_offset).
        at: Instant,
    },
    /// Packets that a port sent were lost. They came faster than the connection's function or the
    /// system takes them, could not be read, or were not of the version of MIDI that the port has
    /// agreed to.
    ///
    /// All that was sent before them has come before this event. One of them can have been the end
    /// of a note: end the notes that are down on the port here.
    #[non_exhaustive]
    PacketsLost {
        /// The port.
        port: PortId,
        /// How many, since the last time.
        losses: Losses,
    },
    /// A port was closed. Its device was unplugged, or it changed its version of MIDI and is
    /// opened again at once, or the connection
    /// [no longer asks for it](InputConnection::set_config).
    ///
    /// Notes that were down on it get no end: end them here.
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
    /// [`state`](InputConnection::state) is [`Lost`](crate::ConnectionState::Lost) with no error.
    ///
    /// A connection that asks for all ports never says it.
    Missing,
    /// A port could not be opened, such as one that another program has to itself.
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
    /// The MIDI system failed. A `Closed` came before for each port that was open, and nothing
    /// comes after this.
    Ended(Error),
}

/// A connection to the MIDI ports that an [`InputConfig`] asks for.
///
/// [`Ports::connect_input`](crate::Ports::connect_input) makes one. When it is dropped, its
/// function is not called again, and the thread of `Ports` closes the ports that no other
/// connection uses, as soon as it is not busy with another port.
#[must_use = "the ports are closed when it is dropped"]
pub struct InputConnection {
    ports: Arc<MidiSystem>,
    id: u64,
    cell: Arc<ConnectionCell<InputConfig>>,
}

impl InputConnection {
    pub(crate) const fn new(
        ports: Arc<MidiSystem>,
        id: u64,
        cell: Arc<ConnectionCell<InputConfig>>,
    ) -> Self {
        Self { ports, id, cell }
    }

    /// Asks for the ports of `config` instead, and returns at once.
    ///
    /// A port that both ask for stays as it is: it says nothing, and what it sends goes on coming.
    /// A port that only the old one asks for says [`Closed`](InputEvent::Closed), and one that only
    /// the new one asks for is opened as at the start.
    ///
    /// It can be called from the functions of connections, this one's too.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_connection::{InputConfig, InputConnection};
    ///
    /// # fn listen_to_all(keyboards: &InputConnection) {
    /// keyboards.set_config(InputConfig::default());
    /// # }
    /// ```
    pub fn set_config(&self, config: InputConfig) {
        self.cell.set_config(config.normalized());
        self.ports.connections.wake();
    }

    /// Opens the ports of the config again, also those that are open and those that did not open,
    /// and returns at once.
    ///
    /// Call it when the user asks for it, such as with a "try again" button. A port that could not
    /// be opened is tried again by itself anyway, after a second and then at intervals that grow
    /// to eight, so for such a port this only saves the wait.
    ///
    /// The thread of [`Ports`](crate::Ports) does it. Each open port is left, with
    /// [`Closed`](InputEvent::Closed) and no error, and opened as at the start, with
    /// [`Opened`](InputEvent::Opened). A port that another connection uses too stays open for that
    /// one: the system's port is closed only if nobody else uses it. One that did not open is
    /// tried now, the waits begin anew, and [`NotOpened`](InputEvent::NotOpened) comes again if it
    /// fails again.
    ///
    /// [`state`](Self::state) reads [`Opening`](ConnectionState::Opening) from this call on.
    /// Several calls before the thread gets to them are one. It does nothing once the connection
    /// has ended, nor while no port is there, so [`Missing`](InputEvent::Missing) does not come a
    /// second time.
    ///
    /// It can be called from the functions of connections, this one's too.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn try_again(keyboards: &tutti_midi_connection::InputConnection) {
    /// keyboards.reopen();
    /// # }
    /// ```
    pub fn reopen(&self) {
        self.cell.ask_to_reopen();
        self.ports.connections.wake();
    }

    /// Returns the config that was set last, which may not be applied yet.
    ///
    /// It can be called from the functions of connections, this one's too.
    #[must_use]
    pub fn config(&self) -> InputConfig {
        self.cell.config()
    }

    /// Returns the ports that are open now.
    #[must_use]
    pub fn open_ports(&self) -> Vec<Port> {
        self.cell.open_ports()
    }

    /// Returns the ports that could not be opened, and why. They are tried again, except those of
    /// which an equal device is open instead.
    #[must_use]
    pub fn ports_not_opened(&self) -> Vec<(Port, Error)> {
        self.cell.ports_not_opened()
    }

    /// Returns how many packets were lost, of all ports since the connection was made: the sum of
    /// what [`InputEvent::PacketsLost`] has reported.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.cell.losses()
    }

    /// Returns where the connection is now.
    #[must_use]
    pub fn state(&self) -> ConnectionState {
        self.cell.state()
    }

    /// Returns why the connection has ended, or `None` while it goes on.
    ///
    /// The MIDI system can fail, and the connection's function can panic. A port that is missing or
    /// could not be opened does not end the connection.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.cell.error()
    }
}

impl Drop for InputConnection {
    fn drop(&mut self) {
        self.ports
            .connections
            .remove_connection::<InputPorts>(self.id, &self.cell);
    }
}

impl fmt::Debug for InputConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InputConnection")
            .field("open_ports", &self.open_ports())
            .finish_non_exhaustive()
    }
}
