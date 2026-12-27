//! [`PortsAndConnections`]: which ports are to be open for which connections, for inputs and
//! outputs alike.

use tutti_midi_os::tutti_midi_time::Clock;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Client, Error, OsPortIdentity, Port, PortDirection};
use tutti_rt_lock::Mutex;
use tutti_rt_panic::catch;
use web_time::Instant;

use super::Connections;
use super::failed_ports::{FailedPorts, MAX_RETRY_DELAY, RETRY_DELAY};

/// Whether connections are inputs or outputs, and what differs between them.
pub(crate) trait PortKind: Sized {
    /// An open port.
    type Handle;
    /// What the app's function is told.
    type Event;
    /// What a connection of this kind has besides what both have.
    type ConnectionState;

    fn table(connections: &Connections) -> &Mutex<PortsAndConnections<Self>>;

    fn has_direction(direction: PortDirection) -> bool;

    fn open_port(
        connections: &Connections,
        client: &Client,
        port: &Port,
    ) -> Result<Self::Handle, Error>;

    fn is_closed(handle: &Self::Handle) -> bool;

    fn error(handle: &Self::Handle) -> Option<Error>;

    fn protocol(handle: &Self::Handle) -> Option<Protocol>;

    /// Gives the app what has arrived, and returns the losses of the port that the connections
    /// know of now. `clock` is the clock of the client.
    fn read(
        port: &Port,
        handle: &Self::Handle,
        connected: &mut [Connected<Self>],
        clock: Clock,
    ) -> Losses;

    /// Lets the connection use the port, before it is told that the port is open.
    fn attach(record: &mut Self::ConnectionState, handle: &Self::Handle, known_losses: Losses);

    /// Takes the port from the connection, before it is told that the port is closed, or as the
    /// connection ends.
    fn detach(record: &mut Self::ConnectionState);

    /// Closes a port and returns what was lost by that. It can wait for the system, so no lock is
    /// taken.
    fn close(handle: Self::Handle) -> Losses;

    /// Lets go of a port that was never used, without waiting.
    fn discard(handle: Self::Handle);

    /// Counts what was lost as a port of the connection was closed.
    fn add_losses(record: &mut Self::ConnectionState, losses: Losses);

    fn opened(port: Port) -> Self::Event;
    fn closed(port: Port, error: Option<Error>) -> Self::Event;
    fn not_opened(port: Port, error: Error) -> Self::Event;
    fn ended(error: Error) -> Self::Event;
}

pub(crate) struct PortsAndConnections<K: PortKind> {
    next_id: u64,
    connected: Vec<Connected<K>>,
    /// Each port once, for all connections that want it. Some systems open a port only once.
    open: Vec<OpenPort<K>>,
    failed: FailedPorts,
}

impl<K: PortKind> Default for PortsAndConnections<K> {
    fn default() -> Self {
        Self {
            next_id: 0,
            connected: Vec::new(),
            open: Vec::new(),
            failed: FailedPorts::default(),
        }
    }
}

/// A connection of the app.
pub(crate) struct Connected<K: PortKind> {
    id: u64,
    /// The one port it wants, or `None` for all of them.
    pub(super) chosen: Option<OsPortIdentity>,
    on_event: Box<dyn FnMut(K::Event) + Send>,
    /// The open ports that it has been told of.
    pub(crate) open: Vec<ConnectedPort>,
    /// The ports that could not be opened, of which it has been told, and why.
    pub(crate) not_opened: Vec<(Port, Error)>,
    pub(crate) error: Option<Error>,
    pub(crate) state: K::ConnectionState,
}

pub(crate) struct ConnectedPort {
    pub(crate) port: Port,
    /// What the port had lost when the connection was last told, or before it knew of the port.
    pub(super) known_losses: Losses,
}

struct OpenPort<K: PortKind> {
    port: Port,
    handle: K::Handle,
    opened_at: Instant,
    /// Whether no connection has been told of it yet.
    is_new: bool,
}

/// A port that has been taken out, to be closed.
pub(super) struct ClosedPort<K: PortKind> {
    /// The connections that were using it.
    connection_ids: Vec<u64>,
    handle: K::Handle,
}

impl<K: PortKind> ClosedPort<K> {
    pub(super) fn into_parts(self) -> (Vec<u64>, K::Handle) {
        (self.connection_ids, self.handle)
    }
}

/// Whether both are the same device under the same number.
pub(super) fn is_same(port: &Port, other: &Port) -> bool {
    port.id == other.id && port.identity == other.identity
}

impl<K: PortKind> PortsAndConnections<K> {
    /// Adds a connection and returns its number.
    pub(super) fn add(&mut self, mut connected: Connected<K>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        connected.id = id;
        self.connected.push(connected);
        id
    }

    pub(super) fn remove(&mut self, id: u64) -> Option<Connected<K>> {
        let index = self
            .connected
            .iter()
            .position(|connected| connected.id == id);
        index.map(|index| self.connected.swap_remove(index))
    }

    pub(super) fn find_connection(&self, id: u64) -> &Connected<K> {
        let connected = self.connected.iter().find(|connected| connected.id == id);
        connected.expect("a connection is removed when it is dropped")
    }

    pub(super) fn add_losses(&mut self, connection_ids: &[u64], losses: Losses) {
        if losses == Losses::ZERO {
            return;
        }
        let connected = self.connected.iter_mut();
        for connected in connected.filter(|connected| connection_ids.contains(&connected.id)) {
            K::add_losses(&mut connected.state, losses);
        }
    }

    /// Gives the app what has arrived. Returns whether the thread has something to close. `clock`
    /// is the clock of the client.
    pub(super) fn read_all(&mut self, clock: Clock) -> bool {
        for open in &self.open {
            K::read(&open.port, &open.handle, &mut self.connected, clock);
        }
        let is_unwanted = |open: &OpenPort<K>| {
            !self
                .connected
                .iter()
                .any(|connected| connected.is_using(&open.port))
        };
        let mut open = self.open.iter();
        let has_unused_port = open.any(|open| K::is_closed(&open.handle) || is_unwanted(open));
        let mut connected = self.connected.iter();
        has_unused_port
            || connected.any(|connected| connected.error.is_some() && !connected.open.is_empty())
    }

    /// Takes out the ports that no connection wants, or that do not work.
    pub(super) fn close_ports(&mut self, ports: &[Port], clock: Clock) -> Vec<ClosedPort<K>> {
        for connected in &mut self.connected {
            if connected.error.is_some() {
                connected.open.clear();
            }
            let is_listed = |port: &Port| ports.iter().any(|listed| is_same(listed, port));
            connected.not_opened.retain(|(port, _)| is_listed(port));
        }
        let all_open = std::mem::take(&mut self.open);
        let has_taker = |port: &Port| {
            let mut connected = self.connected.iter();
            connected.any(|connected| {
                let wanted = connected.find_wanted(ports, &all_open, &self.failed);
                wanted.contains(&port)
            })
        };
        let is_wanted = |open: &OpenPort<K>| {
            let listed = ports.iter().find(|port| is_same(port, &open.port));
            // A port in another version of MIDI has to be opened again.
            listed.is_some_and(|port| port.protocol == K::protocol(&open.handle) && has_taker(port))
        };
        let kept = all_open.iter();
        let kept: Vec<_> = kept
            .map(|open| !K::is_closed(&open.handle) && is_wanted(open))
            .collect();
        let mut closed = Vec::new();
        for (open, is_kept) in all_open.into_iter().zip(kept) {
            if is_kept {
                self.open.push(open);
            } else {
                closed.push(open);
            }
        }
        // A port that is gone, or that nobody asks for any more, starts anew.
        self.failed.retain(|failed| {
            let mut connected = self.connected.iter();
            ports.iter().any(|port| is_same(port, failed))
                && connected.any(|connected| connected.error.is_none() && connected.accepts(failed))
        });
        let closed = closed.into_iter();
        closed
            .map(|open| self.close_port(open, ports, clock))
            .collect()
    }

    /// Records why one port is closed, and tells the connections that use it.
    fn close_port(&mut self, open: OpenPort<K>, ports: &[Port], clock: Clock) -> ClosedPort<K> {
        // What came before the end belongs to the port.
        K::read(&open.port, &open.handle, &mut self.connected, clock);
        let is_listed = ports.iter().any(|port| is_same(port, &open.port));
        let failure = K::error(&open.handle);
        if let Some(failure) = failure.as_ref().filter(|_| is_listed) {
            if open.opened_at.elapsed() > MAX_RETRY_DELAY {
                // It has worked for long enough to begin with short waits again.
                self.failed.forget(&open.port);
            }
            // One that is gone for a moment is tried at once.
            let is_gone = matches!(failure, Error::NotFound(_));
            let failed = self.failed.add(&open.port, None);
            if is_gone && failed.retry_delay == RETRY_DELAY {
                failed.retry_at = Instant::now();
            }
        }
        let failure = failure.filter(|error| !matches!(error, Error::NotFound(_)));
        let mut connection_ids = Vec::new();
        for connected in &mut self.connected {
            if connected.close(&open.port, failure.as_ref()) {
                connection_ids.push(connected.id);
            }
        }
        ClosedPort {
            connection_ids,
            handle: open.handle,
        }
    }

    /// Takes all open ports out.
    pub(super) fn take_open(&mut self) -> Vec<K::Handle> {
        let open = std::mem::take(&mut self.open);
        open.into_iter().map(|open| open.handle).collect()
    }

    /// Returns the ports to open now.
    pub(super) fn find_missing(&self, ports: &[Port]) -> Vec<Port> {
        let now = Instant::now();
        let has_to_wait = |port: &Port| self.failed.find_retry(port) > Some(now);
        let mut missing: Vec<Port> = Vec::new();
        for connected in &self.connected {
            for port in connected.find_wanted(ports, &self.open, &self.failed) {
                let is_open = self.open.iter().any(|open| is_same(&open.port, port));
                if !is_open && !has_to_wait(port) && !missing.contains(port) {
                    missing.push(port.clone());
                }
            }
        }
        missing
    }

    /// Returns when a port has to be tried again.
    pub(super) fn next_retry(&self, ports: &[Port]) -> Option<Instant> {
        let is_open = |port: &Port| self.open.iter().any(|open| is_same(&open.port, port));
        let wanted = self.connected.iter();
        let wanted =
            wanted.flat_map(|connected| connected.find_wanted(ports, &self.open, &self.failed));
        let missing = wanted.filter(|port| !is_open(port));
        // One that has not failed is wanted since another failed, and is tried at once.
        missing
            .map(|port| self.failed.find_retry(port).unwrap_or_else(Instant::now))
            .min()
    }

    pub(super) fn add_open(&mut self, port: Port, handle: K::Handle) {
        self.failed.clear_refusal(&port);
        self.open.push(OpenPort {
            port,
            handle,
            opened_at: Instant::now(),
            is_new: true,
        });
    }

    /// Remembers that the port could not be opened.
    pub(super) fn add_failure(&mut self, port: &Port, error: Error) {
        self.failed.add(port, Some(error));
    }

    /// Tells each connection of the ports that it wants, and does not know to be open or not to open.
    pub(super) fn notify_connections(&mut self, ports: &[Port], clock: Clock) {
        for open_index in 0..self.open.len() {
            let is_new = std::mem::take(&mut self.open[open_index].is_new);
            for index in 0..self.connected.len() {
                let open = &self.open[open_index];
                let connected = &self.connected[index];
                let wanted = connected.find_wanted(ports, &self.open, &self.failed);
                let is_wanted = wanted.iter().any(|port| is_same(port, &open.port));
                if !is_wanted || connected.is_using(&open.port) {
                    continue;
                }
                let known_losses = if is_new {
                    Losses::ZERO
                } else {
                    // What came before is not for this connection.
                    K::read(&open.port, &open.handle, &mut self.connected, clock)
                };
                self.connected[index].open(&open.port, &open.handle, known_losses);
            }
        }
        for (port, error) in self.failed.refusals() {
            for connected in &mut self.connected {
                // One that has found another device does not try this one any more.
                let has_found = connected.chosen.is_some() && !connected.open.is_empty();
                if connected.accepts(port) && !has_found {
                    connected.report_not_opened(port, error);
                }
            }
        }
    }

    /// Tells all connections that the system has failed. Their ports are closed before.
    pub(super) fn end(&mut self, error: &Error) {
        for connected in &mut self.connected {
            connected.send(K::ended(error.clone()));
            connected.error.get_or_insert_with(|| error.clone());
        }
    }
}

impl<K: PortKind> Connected<K> {
    pub(crate) fn new(
        chosen: Option<OsPortIdentity>,
        on_event: Box<dyn FnMut(K::Event) + Send>,
        state: K::ConnectionState,
    ) -> Self {
        Self {
            // The table gives the number.
            id: 0,
            chosen,
            on_event,
            open: Vec::new(),
            not_opened: Vec::new(),
            error: None,
            state,
        }
    }

    /// Calls the app's function, unless the connection has ended.
    pub(super) fn send(&mut self, event: K::Event) {
        if self.error.is_none() && catch(|| (self.on_event)(event)).is_err() {
            // The thread closes the ports that no other connection wants.
            self.error = Some(Error::Panicked);
            K::detach(&mut self.state);
        }
    }

    /// Whether it has been told that the port is open, and still uses it.
    pub(super) fn is_using(&self, port: &Port) -> bool {
        let mut known = self.open.iter();
        self.error.is_none() && known.any(|known| is_same(&known.port, port))
    }

    /// Whether it asks for this port.
    fn accepts(&self, port: &Port) -> bool {
        let chosen = self.chosen.as_ref();
        chosen.is_none_or(|identity| *identity == port.identity)
    }

    /// Returns which of `ports` have to be open for it.
    fn find_wanted<'a>(
        &self,
        ports: &'a [Port],
        open: &[OpenPort<K>],
        failed: &FailedPorts,
    ) -> Vec<&'a Port> {
        if self.error.is_some() {
            return Vec::new();
        }
        let mut wanted: Vec<_> = ports.iter().filter(|port| self.accepts(port)).collect();
        if self.chosen.is_some() {
            // Of equal devices, the one that is open stays. Else it is one that another connection
            // has, or the next to try. One that has not failed comes first.
            let is_known = |port: &Port| self.open.iter().any(|known| is_same(&known.port, port));
            let is_open = |port: &Port| {
                let mut open = open.iter();
                open.any(|open| !K::is_closed(&open.handle) && is_same(&open.port, port))
            };
            let best = wanted
                .iter()
                .copied()
                .min_by_key(|port| (!is_known(port), !is_open(port), failed.find_retry(port)));
            wanted.clear();
            wanted.extend(best);
        }
        wanted
    }

    fn open(&mut self, port: &Port, handle: &K::Handle, known_losses: Losses) {
        let is_only_one = self.chosen.is_some();
        self.not_opened
            .retain(|(other, _)| !is_only_one && !is_same(other, port));
        self.open.push(ConnectedPort {
            port: port.clone(),
            known_losses,
        });
        K::attach(&mut self.state, handle, known_losses);
        self.send(K::opened(port.clone()));
    }

    fn report_not_opened(&mut self, port: &Port, error: &Error) {
        if !self
            .not_opened
            .iter()
            .any(|(other, _)| is_same(other, port))
        {
            self.not_opened.push((port.clone(), error.clone()));
            self.send(K::not_opened(port.clone(), error.clone()));
        }
    }

    /// Says that the port is closed, if it was open for this connection, and returns whether it
    /// was.
    fn close(&mut self, port: &Port, error: Option<&Error>) -> bool {
        let mut open = self.open.iter();
        let Some(index) = open.position(|open| is_same(&open.port, port)) else {
            return false;
        };
        let known = self.open.remove(index);
        K::detach(&mut self.state);
        self.send(K::closed(known.port, error.cloned()));
        true
    }
}
