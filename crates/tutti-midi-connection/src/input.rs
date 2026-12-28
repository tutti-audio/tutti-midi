//! [`InputConnection`]: MIDI from whichever ports there are.

use std::fmt;
use std::sync::Arc;

use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Error, OsPortIdentity, Port, PortId};
use web_time::Instant;

use crate::ConnectionState;
use crate::connections::{ConnectionEntry, InputPorts, SharedConfig};
use crate::ports::MidiSystem;

/// Which ports [`Ports::connect_input`](crate::Ports::connect_input) connects.
///
/// The default is every port that sends to the computer, also those that are plugged in later.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
#[non_exhaustive]
pub struct InputConfig {
    /// The one port to connect, or `None` for all of them.
    ///
    /// No other one takes its place while it is missing.
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux two equal devices have the same identity. One of them is connected, and if it
    /// cannot be opened, another is tried.
    pub port: Option<OsPortIdentity>,
}

impl InputConfig {
    /// Creates the configuration for one port. Its [identity](Port::identity) can be saved.
    ///
    /// [`Ports`](crate::Ports) has an example.
    #[must_use]
    pub const fn port(identity: OsPortIdentity) -> Self {
        Self {
            port: Some(identity),
        }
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
        /// When it arrived.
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
    config: Arc<SharedConfig<InputConfig>>,
}

impl InputConnection {
    pub(crate) const fn new(
        ports: Arc<MidiSystem>,
        id: u64,
        config: Arc<SharedConfig<InputConfig>>,
    ) -> Self {
        Self { ports, id, config }
    }

    fn read<R>(&self, read: impl FnOnce(&ConnectionEntry<InputPorts>) -> R) -> R {
        self.ports.connections.read_connection(self.id, read)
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
        self.config.set(config);
        self.ports.connections.wake();
    }

    /// Returns the config that was set last, which may not be applied yet.
    ///
    /// It can be called from the functions of connections, this one's too.
    #[must_use]
    pub fn config(&self) -> InputConfig {
        self.config.get()
    }

    /// Returns the ports that are open now.
    #[must_use]
    pub fn open_ports(&self) -> Vec<Port> {
        self.read(|entry| {
            let ports = entry.open_ports.iter().map(|open| open.port.clone());
            ports.collect()
        })
    }

    /// Returns the ports that could not be opened, and why. They are tried again, except those of
    /// which an equal device is open instead.
    #[must_use]
    pub fn ports_not_opened(&self) -> Vec<(Port, Error)> {
        self.read(|entry| entry.ports_not_opened.clone())
    }

    /// Returns how many packets were lost, of all ports since the connection was made: the sum of
    /// what [`InputEvent::PacketsLost`] has reported.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.read(|entry| entry.state)
    }

    /// Returns where the connection is now.
    ///
    /// The functions of connections must not call it: that would wait for itself.
    #[must_use]
    pub fn state(&self) -> ConnectionState {
        let client = self.ports.client();
        self.ports.connections.state::<InputPorts>(self.id, client)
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

impl Drop for InputConnection {
    fn drop(&mut self) {
        self.ports
            .connections
            .remove_connection::<InputPorts>(self.id);
    }
}

impl fmt::Debug for InputConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InputConnection")
            .field("open_ports", &self.open_ports())
            .finish_non_exhaustive()
    }
}
