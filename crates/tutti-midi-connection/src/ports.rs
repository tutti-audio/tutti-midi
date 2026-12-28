//! [`Ports`]: the MIDI ports of the computer.

use std::fmt;
use std::sync::Arc;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::thread;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::time::Duration;

use tutti_midi_os::custom::WasmNotSend;
use tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
use tutti_midi_os::tutti_ump::discovery::Endpoint;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Builder, Client, Error, Port};
use tutti_rt_notify::Notifier;

use crate::connections::{
    BoxedFunction, ConnectionCell, ConnectionEntry, Connections, InputPorts, OutputPorts, PortKind,
    SendRoute, VirtualRoute, call_without_functions, is_in_function,
};
use crate::input::{InputConfig, InputConnection, InputEvent};
use crate::output::{OutputConfig, OutputConnection, OutputEvent};
use crate::page_local::PageLocal;
use crate::ready::PortsReady;
use crate::virtual_port::{VirtualPort, VirtualPortEvent};

/// How long a drop waits for the system to close the ports.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

/// The MIDI ports of the computer, and what keeps connections to them.
///
/// Clones are the same `Ports`, and only they are equal. When the last one, the last connection and
/// the last [`VirtualPort`] are dropped, all ports are closed. That drop waits for the system, for
/// at most a second, so do not let it happen on the audio thread. A port that takes longer is
/// closed afterwards.
///
/// Within that second, what was sent to an output and is due by then still comes out.
///
/// # In a web page
///
/// `Ports` and its connections are `Send` and `Sync` there as elsewhere, but the ports belong to
/// the thread that opened them. Only a build with threads has another one. On such a thread
/// `connect_input` and `connect_output` return a connection that has ended with
/// [`Error::Unsupported`], `send_at` is `Disconnected`, and [`list`](Self::list) and
/// [`error`](Self::error) answer what the ports' thread last saw. What `set_config`, `reopen`,
/// `release`, `give_up` and a drop ask for is done when the ports' thread next has something to
/// do: at a timer that is set, at a change of the ports, or at a call on that thread. While
/// nothing is due there is no timer, so that can take long.
///
/// # What a connection's function may call
///
/// The function given to [`connect_input`](Self::connect_input) or
/// [`connect_output`](Self::connect_output) may call, of any connection, its own too:
///
/// - every read: `state`, `open_ports` or `open_port`, `ports_not_opened`, `error`, `losses` and
///   `config`, and print the connection;
/// - `set_config`;
/// - [`send_at`](crate::OutputConnection::send_at),
///   [`give_up`](crate::OutputConnection::give_up) and
///   [`release`](crate::OutputConnection::release) of an output.
/// - `reopen` of any connection.
///
/// And of `Ports`: [`list`](Self::list), [`error`](Self::error), [`ready`](Self::ready) and
/// [`add_change_notifier`](Self::add_change_notifier). By the time a connection has an event, the
/// ports are listed, so [`recv`](crate::PortsReady::recv) returns at once.
///
/// In the function of an event, the reads say what the event says: at `Opened` the port is in
/// `open_ports` and the state is `Running`, and at `Closed` it is gone from it.
///
/// It may drop connections and `Ports`, its own connection too. A function that is dropped this
/// way is not called again, but a call of it that runs on another thread then finishes, where a
/// drop outside every function waits for it. The last handle of `Ports` that is dropped in a
/// function does not wait for the ports to close.
///
/// It must not call [`connect_input`](Self::connect_input),
/// [`connect_output`](Self::connect_output) or [`publish`](Self::publish), which would wait for
/// the function itself to return: they panic instead. Send what is needed to another thread, and
/// connect there.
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
/// let config = InputConfig::port(&ports.list()[choice]);
/// let keyboard = ports.connect_input(config, |event| println!("{event:?}"));
/// # Ok::<(), tutti_midi_connection::tutti_midi_os::Error>(())
/// ```
#[derive(Clone)]
pub struct Ports(Arc<MidiSystem>);

pub(crate) struct MidiSystem {
    /// Empty only while it is dropped.
    client: Option<Arc<PageLocal<Client>>>,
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
        let (client, connections) = open_client(builder)?;
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        start_thread(&client, &connections)?;
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        connections.start_page_steps(Arc::clone(&client));
        Ok(Self::new(client, connections))
    }

    /// Adds a connection with its function, and returns its number. On another thread of a page
    /// than the one of these `Ports`, the function could not be called: the connection has ended.
    fn add_connection<K: PortKind>(
        &self,
        mut entry: ConnectionEntry<K>,
        cell: &ConnectionCell<K::Config>,
        on_event: BoxedFunction<K>,
    ) -> u64 {
        if !self.0.connections.is_on_page_thread() {
            cell.mark_ended(Error::Unsupported(
                "a connection is made on the thread of the page that opened the Ports",
            ));
            return u64::MAX;
        }
        entry.set_function(PageLocal::new(on_event));
        self.0.connections.add_connection(entry)
    }

    pub(crate) fn new(client: Arc<PageLocal<Client>>, connections: Arc<Connections>) -> Self {
        Self(Arc::new(MidiSystem {
            client: Some(client),
            connections,
        }))
    }

    /// Returns what waits until the system has listed its ports: a future, which also has a
    /// blocking `recv_timeout`, except in a web page.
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
        let ports = self.0.client().with(Client::ports);
        ports.unwrap_or_else(|| self.0.connections.last_listed_ports())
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
        let error = self.0.client().with(Client::error);
        error.unwrap_or_else(|| self.0.connections.system_failure())
    }

    /// Connects the ports that `config` asks for, now and whenever they are plugged in, until the
    /// connection is dropped.
    ///
    /// Any number of connections can share a port, which is open once for all of them.
    ///
    /// `on_event` gets what they send, and is told when one opens or closes. It is called for one
    /// event at a time, on a thread of the system or of these `Ports`. All connections wait for it,
    /// so it must be quick. [What it may call](Ports#what-a-connections-function-may-call) says
    /// what it can do with `Ports` and the connections.
    ///
    /// If it panics, the connection ends with [`Error::Panicked`]. See [`InputConnection::error`].
    ///
    /// No function of a connection is called from inside this call, `connect_output`,
    /// `set_config`, `reopen` or a drop, on any platform. The function hears of nothing before
    /// this has returned.
    ///
    /// # Panics
    ///
    /// If it is called from the function of a connection, of these `Ports` or of others, or as
    /// something that such a function captured is dropped on the thread of `Ports`.
    /// [What a function may call](Ports#what-a-connections-function-may-call) says what to do
    /// instead.
    pub fn connect_input(
        &self,
        config: InputConfig,
        on_event: impl FnMut(InputEvent) + WasmNotSend + 'static,
    ) -> InputConnection {
        assert!(
            !is_in_function(),
            "connect_input was called from the function of a connection, which would wait for \
             itself: send what is needed to another thread, and connect there"
        );
        let config = config.normalized();
        let cell = Arc::new(ConnectionCell::new(config.clone()));
        let entry =
            ConnectionEntry::<InputPorts>::new(config, Arc::clone(&cell), None, Losses::ZERO);
        let id = self.add_connection(entry, &cell, Box::new(on_event));
        InputConnection::new(Arc::clone(&self.0), id, cell)
    }

    /// Makes a MIDI port of this program, which other programs see and connect to.
    ///
    /// `endpoint` says what the port is and speaks, and needs a Device Identity. `on_event` gets
    /// what other programs send to it, and is told when it fails. It is called for one event at a
    /// time, on a thread of the system or of these `Ports`, and follows the rules of the function
    /// of a connection: [what it may call](Ports#what-a-connections-function-may-call), with the
    /// calls of a [`VirtualPortSender`](crate::VirtualPortSender) too. If it panics, the port
    /// ends with [`Error::Panicked`], and its notes are ended.
    ///
    /// The port is there when this returns, which can take a moment. No function is called from
    /// inside this call, nor from inside [`VirtualPort::close`] or the drop.
    ///
    /// The system wants the main thread for this, which `main` shows.
    ///
    /// # Errors
    ///
    /// Those of [`Client::publish`], among them
    /// [`NoDeviceIdentity`](Error::NoDeviceIdentity), and
    /// [`Unsupported`](Error::Unsupported) where the system makes no virtual port: Windows and
    /// web browsers.
    ///
    /// # Panics
    ///
    /// If it is called from the function of a connection or of a virtual port.
    ///
    /// # Examples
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
    /// use tutti_midi_connection::{Ports, VirtualPortEvent};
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
    /// let port = ports.publish(main, &endpoint, |event| {
    ///     if let VirtualPortEvent::Received { packet, .. } = event {
    ///         println!("{packet:?}");
    ///     }
    /// })?;
    ///
    /// // For another thread.
    /// let sender = port.sender();
    /// let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    /// sender.send_at(Instant::now(), &[note_on])?;
    /// // Ends the note, and removes the port.
    /// port.close()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn publish(
        &self,
        main: MainThreadMarker,
        endpoint: &Endpoint,
        on_event: impl FnMut(VirtualPortEvent) + WasmNotSend + 'static,
    ) -> Result<VirtualPort, Error> {
        assert!(
            !is_in_function(),
            "publish was called from the function of a connection or of a virtual port: send what \
             is needed to the main thread, and publish there"
        );
        let publish = |client: &Client| client.publish(main, endpoint);
        let published = call_without_functions(|| self.0.client().with(publish));
        let published = published.unwrap_or(Err(Error::Unsupported(
            "a port is published on the thread of the page that opened the Ports",
        )))?;
        let connections = &self.0.connections;
        let route = Arc::new(VirtualRoute::to(
            published.sender(),
            published.protocol(),
            connections.clock(),
        ));
        let receiver = published.receiver();
        connections.add_virtual_port(Arc::clone(&route), receiver, Box::new(on_event));
        Ok(VirtualPort::new(published, route, Arc::clone(&self.0)))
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
    /// connections, wait for it, so it must be quick.
    /// [What it may call](Ports#what-a-connections-function-may-call) says what it can do with
    /// `Ports` and the connections.
    ///
    /// If it panics, the connection ends with [`Error::Panicked`]. See
    /// [`OutputConnection::error`].
    ///
    /// As with [`connect_input`](Self::connect_input), it is not called from inside this call.
    ///
    /// # Examples
    ///
    /// Set up a synthesizer each time it is plugged in:
    ///
    /// ```no_run
    /// use std::sync::mpsc;
    /// use tutti_midi_connection::tutti_midi_os::SavedPort;
    /// use tutti_midi_connection::{OutputConfig, OutputEvent, Ports};
    ///
    /// # fn set_up(ports: &Ports, saved: SavedPort) {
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
    ///
    /// # Panics
    ///
    /// If it is called from the function of a connection, of these `Ports` or of others, or as
    /// something that such a function captured is dropped on the thread of `Ports`.
    /// [What a function may call](Ports#what-a-connections-function-may-call) says what to do
    /// instead.
    pub fn connect_output(
        &self,
        config: OutputConfig,
        on_event: impl FnMut(OutputEvent) + WasmNotSend + 'static,
    ) -> OutputConnection {
        assert!(
            !is_in_function(),
            "connect_output was called from the function of a connection, which would wait for \
             itself: send what is needed to another thread, and connect there"
        );
        let config = config.normalized();
        let route = Arc::new(SendRoute::new(config.clone()));
        let cell = Arc::clone(&route.cell);
        let state = Arc::clone(&route);
        let entry = ConnectionEntry::<OutputPorts>::new(config, Arc::clone(&cell), None, state);
        let id = self.add_connection(entry, &cell, Box::new(on_event));
        OutputConnection::new(Arc::clone(&self.0), id, route)
    }
}

/// Opens the client, and what keeps the connections to it.
pub(crate) fn open_client(
    builder: Builder,
) -> Result<(Arc<PageLocal<Client>>, Arc<Connections>), Error> {
    let connections = Arc::new(Connections::new());
    let notified_connections = Arc::clone(&connections);
    let builder = builder.notify(move || notified_connections.read_client());
    let client = builder.open()?;
    let clock = client.clock();
    let client = Arc::new(PageLocal::new(client));
    connections.set_client(Arc::downgrade(&client), clock);
    Ok((client, connections))
}

/// Starts the thread that opens and closes the ports.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn start_thread(
    client: &Arc<PageLocal<Client>>,
    connections: &Arc<Connections>,
) -> Result<(), Error> {
    let thread = thread::Builder::new().name("tutti-midi-connection".to_owned());
    let thread = thread.spawn({
        let (client, connections) = (Arc::clone(client), Arc::clone(connections));
        move || {
            client.with(|client| connections.run(client));
            drop(client);
            connections.mark_thread_ended();
        }
    });
    thread.map_err(|error| Error::Thread(Arc::new(error)))?;
    Ok(())
}

impl PartialEq for Ports {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Ports {}

impl MidiSystem {
    pub(crate) fn client(&self) -> &PageLocal<Client> {
        self.client.as_ref().expect("it is taken only by a drop")
    }
}

impl Drop for MidiSystem {
    fn drop(&mut self) {
        // So that the thread has the last one: closing it can take long.
        drop(self.client.take());
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        self.connections.stop();
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        {
            // In a function of a connection the thread may be what calls, or may wait for the
            // call.
            let timeout = if is_in_function() {
                Duration::ZERO
            } else {
                CLOSE_TIMEOUT
            };
            self.connections.stop(timeout);
        }
    }
}

impl fmt::Debug for Ports {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("Ports");
        // Another thread of a page cannot read it.
        self.0.client().with(|client| {
            debug.field("client", client);
        });
        debug.finish_non_exhaustive()
    }
}
