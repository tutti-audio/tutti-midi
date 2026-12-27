//! [`Ports`]: the MIDI ports of the computer.

use std::fmt;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Builder, Client, Error, Port};
use tutti_rt_notify::Notifier;

use crate::connections::{
    ConnectionEntry, Connections, InputPorts, OutputPorts, SendRoute, SharedConfig,
};
use crate::input::{InputConfig, InputConnection, InputEvent};
use crate::output::{OutputConfig, OutputConnection, OutputEvent};
use crate::ready::PortsReady;

/// How long a drop waits for the system to close the ports.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

/// The MIDI ports of the computer, and what keeps connections to them.
///
/// Clones are the same `Ports`, and only they are equal. When the last one and the last connection
/// are dropped, all ports are closed. That drop waits for the system, for at most a second, so do
/// not let it happen on the audio thread. A port that takes longer is closed afterwards.
///
/// Within that second, what was sent to an output and is due by then still comes out.
///
/// # Examples
///
/// Let the user choose a keyboard:
///
/// ```no_run
/// use std::time::Duration;
/// use tutti_midi_connection::{InputConfig, Ports};
///
/// let ports = Ports::open()?;
/// ports.ready().recv_timeout(Duration::from_secs(2))?;
/// for port in ports.list() {
///     println!("{}", port.name);
/// }
/// # let choice = 0;
/// // Save this configuration in the settings of the app.
/// let config = InputConfig::port(ports.list()[choice].identity.clone());
/// let keyboard = ports.connect_input(config, |event| println!("{event:?}"));
/// # Ok::<(), tutti_midi_connection::tutti_midi_os::Error>(())
/// ```
#[derive(Clone)]
pub struct Ports(Arc<MidiSystem>);

pub(crate) struct MidiSystem {
    /// Empty only while it is dropped.
    client: Option<Arc<Client>>,
    pub(crate) connections: Arc<Connections>,
}

impl Ports {
    /// Connects to the MIDI system.
    ///
    /// It returns at once. The system may need a moment to list its ports: see
    /// [`ready`](Self::ready). Connections can be made before.
    ///
    /// # Errors
    ///
    /// The errors of [`Builder::open`]. On macOS, one is
    /// [`ResourceBusy`](Error::ResourceBusy) if the program has a [`Client`] or `Ports` already.
    pub fn open() -> Result<Self, Error> {
        Self::open_with(Builder::new())
    }

    /// Connects to the MIDI system with settings, such as the name that other programs see.
    ///
    /// The [`notify`](Builder::notify) function of `builder` is replaced.
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_connection::Ports;
    /// use tutti_midi_connection::tutti_midi_os::Builder;
    ///
    /// let ports = Ports::open_with(Builder::new().name("My Studio"))?;
    /// # Ok::<(), tutti_midi_connection::tutti_midi_os::Error>(())
    /// ```
    pub fn open_with(builder: Builder) -> Result<Self, Error> {
        let connections = Arc::new(Connections::new());
        let notified_connections = Arc::clone(&connections);
        let client = Arc::new(
            builder
                .notify(move || notified_connections.read_client())
                .open()?,
        );
        connections.set_client(Arc::downgrade(&client), client.clock());
        let thread = thread::Builder::new().name("tutti-midi-connection".to_owned());
        let thread = thread.spawn({
            let (client, connections) = (Arc::clone(&client), Arc::clone(&connections));
            move || {
                connections.run(&client);
                drop(client);
                connections.mark_thread_ended();
            }
        });
        thread.map_err(|error| Error::Thread(Arc::new(error)))?;
        Ok(Self(Arc::new(MidiSystem {
            client: Some(client),
            connections,
        })))
    }

    /// Returns what waits until the system has listed its ports: a future, which also has a
    /// blocking [`recv_timeout`](PortsReady::recv_timeout).
    ///
    /// Without waiting, [`list`](Self::list) can be empty right after [`open`](Self::open). Any
    /// number of callers can wait at once.
    ///
    /// # Examples
    ///
    /// See [`Ports`] and [`PortsReady`].
    pub fn ready(&self) -> PortsReady {
        self.0.connections.ready()
    }

    /// Returns the ports that are there now.
    #[must_use]
    pub fn list(&self) -> Vec<Port> {
        self.0.client().ports()
    }

    /// Notifies `notifier` each time what [`list`](Self::list) returns has changed, and when the
    /// MIDI system fails.
    ///
    /// Any number of notifiers can be added. Each is forgotten after its
    /// [`Listener`](tutti_rt_notify::Listener) is dropped. A change from before the call may or may
    /// not be told, so call [`list`](Self::list) after adding one.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_connection::Ports;
    /// use tutti_midi_connection::tutti_rt_notify::Notifiers;
    ///
    /// # async fn follow_ports(ports: &Ports, notifiers: &Notifiers) {
    /// let (notifier, mut listener) = notifiers.notifier();
    /// ports.add_change_notifier(notifier);
    /// loop {
    ///     println!("{} ports", ports.list().len());
    ///     listener.notified().await;
    /// }
    /// # }
    /// ```
    pub fn add_change_notifier(&self, notifier: Notifier) {
        self.0.connections.add_change_notifier(notifier);
    }

    /// Returns why the MIDI system failed, or `None` while it works.
    ///
    /// After a failure nothing is connected any more. Open new `Ports` to try again.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.0.client().error()
    }

    /// Connects the ports that `config` asks for, now and whenever they are plugged in, until the
    /// connection is dropped.
    ///
    /// Any number of connections can share a port, which is open once for all of them.
    ///
    /// `on_event` gets what they send, and is told when one opens or closes. It is called for one
    /// event at a time, on a thread of the system or of these `Ports`. All connections wait for it,
    /// so it must be quick. It may call [`OutputConnection::send_at`], such as to pass on what a
    /// keyboard plays, and `set_config` and `config` of a connection, its own too. It must not call
    /// anything else of `Ports` or of a connection, or print or drop them: that would wait for
    /// itself.
    ///
    /// If it panics, the connection ends with [`Error::Panicked`]. See [`InputConnection::error`].
    pub fn connect_input(
        &self,
        config: InputConfig,
        on_event: impl FnMut(InputEvent) + Send + 'static,
    ) -> InputConnection {
        let config = Arc::new(SharedConfig::new(config));
        let shared_config = Arc::clone(&config);
        let entry =
            ConnectionEntry::<InputPorts>::new(shared_config, Box::new(on_event), Losses::ZERO);
        let id = self.0.connections.add_connection(entry);
        InputConnection::new(Arc::clone(&self.0), id, config)
    }

    /// Connects the port that `config` names, to send to it, now and whenever it is plugged in,
    /// until the connection is dropped.
    ///
    /// Any number of connections can share a port, which is open once for all of them.
    ///
    /// There is no way to connect to every port, so that nothing is sent to a device that the user
    /// did not choose.
    ///
    /// `on_event` is told when the port opens or closes. It is called for one event at a time, on
    /// the thread of these `Ports`. The opening and closing of ports, and most calls of output
    /// connections, wait for it, so it must be quick. It may call [`OutputConnection::send_at`], and
    /// `set_config` and `config` of a connection, its own too, but nothing else of `Ports` or of a
    /// connection, and it must not print or drop them: that would wait for itself.
    ///
    /// If it panics, the connection ends with [`Error::Panicked`]. See
    /// [`OutputConnection::error`].
    ///
    /// # Examples
    ///
    /// Set up a synthesizer each time it is plugged in:
    ///
    /// ```no_run
    /// use std::sync::mpsc;
    /// use tutti_midi_connection::tutti_midi_os::OsPortIdentity;
    /// use tutti_midi_connection::{OutputConfig, OutputEvent, Ports};
    ///
    /// # fn set_up(ports: &Ports, saved: OsPortIdentity) {
    /// let (opened, openings) = mpsc::channel();
    /// let _synth = ports.connect_output(OutputConfig::port(saved), move |event| {
    ///     if let OutputEvent::Opened(port) = event {
    ///         let _ = opened.send(port);
    ///     }
    /// });
    /// for port in openings {
    ///     println!("{} is back: send its settings", port.name);
    /// }
    /// # }
    /// ```
    pub fn connect_output(
        &self,
        config: OutputConfig,
        on_event: impl FnMut(OutputEvent) + Send + 'static,
    ) -> OutputConnection {
        let route = Arc::new(SendRoute::new(config));
        let config = Arc::clone(&route.config);
        let state = Arc::clone(&route);
        let entry = ConnectionEntry::<OutputPorts>::new(config, Box::new(on_event), state);
        let id = self.0.connections.add_connection(entry);
        OutputConnection::new(Arc::clone(&self.0), id, route)
    }
}

impl PartialEq for Ports {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Ports {}

impl MidiSystem {
    pub(crate) fn client(&self) -> &Client {
        self.client.as_ref().expect("it is taken only by a drop")
    }
}

impl Drop for MidiSystem {
    fn drop(&mut self) {
        // So that the thread has the last one: closing it can take long.
        drop(self.client.take());
        self.connections.stop(CLOSE_TIMEOUT);
    }
}

impl fmt::Debug for Ports {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ports")
            .field("client", &self.0.client())
            .finish_non_exhaustive()
    }
}
