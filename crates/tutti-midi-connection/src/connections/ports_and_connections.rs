//! [`PortsAndConnections`]: which ports are to be open for which connections, for inputs and
//! outputs alike.

use std::sync::Arc;

use tutti_midi_os::tutti_midi_time::Clock;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Client, Error, OsPortIdentity, Port, PortDirection, PortMatch, SavedPort};
use tutti_rt_lock::Mutex;
use tutti_rt_panic::catch;
use web_time::Instant;

use super::Connections;
use super::connection_cell::Reading;
use super::failed_ports::{FailedPorts, MAX_RETRY_DELAY, RETRY_DELAY};
use super::in_function;
use super::{ConnectionCell, PortChoice};
use crate::ConnectionState;
use crate::page_local::PageLocal;

/// Whether connections are inputs or outputs, and what differs between them.
pub(crate) trait PortKind: Sized {
    /// An open port.
    type Handle;
    /// What the app's function is told.
    type Event: 'static;
    /// What a connection of this kind has besides what both have.
    type ConnectionState;
    /// What the app asks a connection of this kind for.
    type Config: PortChoice;

    /// Returns what the connection has lost, if this is where that is counted.
    fn losses(_: &Self::ConnectionState) -> Losses {
        Losses::ZERO
    }

    /// Returns the one port that `config` asks for, or `None` for all of them.
    fn chosen_port(config: &Self::Config) -> Option<&SavedPort>;

    fn accepts_same_name(config: &Self::Config) -> bool;

    /// The way that the ports of these connections go.
    const DIRECTION: PortDirection;

    /// Ends what the connection sent to its port, because it asks for another one now. Returns
    /// what has to stay to offer that port the ends it refused.
    fn leave_port(_: &mut Self::ConnectionState) -> Option<Self::ConnectionState> {
        None
    }

    /// Counts what is given up as what stayed for a dropped connection, or for a port that was
    /// left, is removed.
    fn give_up_after_drop(_: &mut Self::ConnectionState) {}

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
        entries: &mut [ConnectionEntry<Self>],
        clock: Clock,
    ) -> Losses;

    /// Lets the connection use the port, before it is told that the port is open.
    fn attach(record: &mut Self::ConnectionState, handle: &Self::Handle, known_losses: Losses);

    /// Takes the port from the connection, before it is told that the port is closed, or as the
    /// connection ends. `is_port_left_open` says that the port stays open for others, and is to be
    /// attached again.
    fn detach(record: &mut Self::ConnectionState, is_port_left_open: bool);

    /// Ends what the connection sent to its port, which stays attached: before the port is left to
    /// be opened again, or as it is removed. What is refused waits.
    fn end_sent_notes(_: &mut Self::ConnectionState) {}

    /// Whether ends that the port refused still wait.
    fn has_waiting_note_ends(_: &Self::ConnectionState) -> bool {
        false
    }

    /// Ends what the connection sent, as far as the port takes it, because the connection has
    /// ended. The rest is counted as lost.
    fn give_up_note_ends(_: &mut Self::ConnectionState) {}

    /// Ends what the connection sent, because it is dropped. Returns whether the port refused some,
    /// so that the connection is kept to offer them again.
    fn end_notes_at_drop(_: &mut Self::ConnectionState) -> bool {
        false
    }

    /// Offers the port what it refused, if that is due at `now`.
    fn retry_note_ends(_: &mut Self::ConnectionState, _now: Instant) {}

    /// Returns when [`retry_note_ends`](Self::retry_note_ends) or
    /// [`is_finished_after_drop`](Self::is_finished_after_drop) has something to do.
    fn next_note_end_retry(_: &Self::ConnectionState) -> Option<Instant> {
        None
    }

    /// Whether a connection that was kept after its drop can go.
    fn is_finished_after_drop(_: &Self::ConnectionState, _now: Instant) -> bool {
        false
    }

    /// Closes a port and returns what was lost by that. It can wait for the system, so no lock is
    /// taken.
    fn close(handle: Self::Handle) -> Losses;

    /// Lets go of a port that was never used, without waiting.
    fn discard(handle: Self::Handle);

    /// Counts what was lost as a port of the connection was closed.
    fn add_losses(record: &mut Self::ConnectionState, losses: Losses);

    fn opened_event(port: Port) -> Self::Event;
    fn closed_event(port: Port, error: Option<Error>) -> Self::Event;
    fn missing_event() -> Self::Event;

    fn not_opened_event(port: Port, error: Error) -> Self::Event;
    fn ended_event(error: Error) -> Self::Event;
}

pub(crate) struct PortsAndConnections<K: PortKind> {
    next_id: u64,
    entries: Vec<ConnectionEntry<K>>,
    /// Each port once, for all connections that use it. Some systems open a port only once.
    open_ports: Vec<OpenPort<K>>,
    failed: FailedPorts,
}

impl<K: PortKind> Default for PortsAndConnections<K> {
    fn default() -> Self {
        Self {
            next_id: 0,
            entries: Vec::new(),
            open_ports: Vec::new(),
            failed: FailedPorts::default(),
        }
    }
}

/// A connection of the app.
pub(crate) struct ConnectionEntry<K: PortKind> {
    id: u64,
    /// The one port it asks for, or `None` for all of them.
    pub(super) chosen_port: Option<SavedPort>,
    /// Whether it takes a port of the saved name while none has the saved identity.
    accepts_same_name: bool,
    /// The config that is applied; `chosen_port` is its port.
    config: K::Config,
    /// What the app reads. The fields here are the source of it, and it is written from them.
    pub(super) cell: Arc<ConnectionCell<K::Config>>,
    /// The ports of the connection's direction that the system lists, once it has listed them.
    listed_ports: Option<Arc<[Port]>>,
    system_failure: Option<Error>,
    /// `None` once it is called no more.
    on_event: Option<EventFunction<K>>,
    life: ConnectionLife,
    /// The open ports that it has been told of.
    pub(crate) open_ports: Vec<ReportedOpenPort>,
    /// The ports that could not be opened, of which it has been told, and why.
    pub(crate) ports_not_opened: Vec<(Port, Error)>,
    /// Why each port that stopped working did, until it is open again.
    ports_failed: Vec<(Port, Error)>,
    /// How often of the app's calls to open the ports again it has followed.
    applied_reopen_calls: u64,
    /// Whether it has been told that its port is missing, in the wait that goes on.
    has_said_missing: bool,
    pub(crate) error: Option<Error>,
    pub(crate) state: K::ConnectionState,
}

/// What a connection in the table is there for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConnectionLife {
    /// It follows what the app sets, until it is seen to be dropped.
    InUse,
    /// The app has dropped it, or left a port: it only offers that port the ends that it refused.
    EndingNotes,
}

#[derive(Clone)]
pub(crate) struct ReportedOpenPort {
    pub(crate) port: Port,
    /// What the port had lost when the connection was last told, or before it knew of the port.
    pub(super) known_losses: Losses,
}

/// The function of the app.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) type BoxedFunction<K> = Box<dyn FnMut(<K as PortKind>::Event) + Send>;
/// The function of the app. In a page it may capture what cannot cross threads.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub(crate) type BoxedFunction<K> = Box<dyn FnMut(<K as PortKind>::Event)>;
/// The function of the app, which in a page stays on the page's thread.
pub(crate) type EventFunction<K> = PageLocal<BoxedFunction<K>>;

struct OpenPort<K: PortKind> {
    port: Port,
    handle: K::Handle,
    opened_at: Instant,
    /// Whether it was closed before the list of ports was read that the thread follows now.
    was_closed_before_list: bool,
    /// Whether no connection has been told of it yet.
    is_new: bool,
    /// Whether it is to be closed because all who use it asked to open it again.
    is_to_reopen: bool,
}

/// A port that has been taken out, to be closed.
pub(super) struct PortToClose<K: PortKind> {
    /// The connections that were using it.
    connection_ids: Vec<u64>,
    handle: K::Handle,
}

impl<K: PortKind> PortToClose<K> {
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
    pub(super) fn add(&mut self, mut entry: ConnectionEntry<K>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        entry.id = id;
        self.entries.push(entry);
        id
    }

    /// Gives every connection the ports of its direction that are listed now.
    pub(super) fn set_listed_ports(&mut self, ports: Option<&[Port]>) {
        let ports: Option<Arc<[Port]>> = ports.map(Arc::from);
        for entry in &mut self.entries {
            entry.listed_ports.clone_from(&ports);
        }
    }

    /// Records that the system has failed, before the connections are told.
    pub(super) fn set_system_failure(&mut self, error: &Error) {
        for entry in &mut self.entries {
            entry.system_failure.get_or_insert_with(|| error.clone());
        }
    }

    /// Writes what each app reads.
    pub(super) fn publish_all(&self) {
        self.entries.iter().for_each(ConnectionEntry::publish);
    }

    /// Removes the connections that were dropped in a function, and returns their functions.
    pub(super) fn remove_dropped(&mut self) -> Vec<EventFunction<K>> {
        let dropped: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| entry.cell.is_dropped() && entry.life == ConnectionLife::InUse)
            .map(|entry| entry.id)
            .collect();
        dropped
            .into_iter()
            .filter_map(|id| self.remove(id))
            .collect()
    }

    /// Removes a connection that the app has dropped, or keeps it until what it sent has ended.
    /// Returns the app's function, which is called no more.
    pub(super) fn remove(&mut self, id: u64) -> Option<EventFunction<K>> {
        let index = self.entries.iter().position(|entry| entry.id == id)?;
        let entry = &mut self.entries[index];
        if K::end_notes_at_drop(&mut entry.state) && entry.error.is_none() {
            entry.life = ConnectionLife::EndingNotes;
            return entry.on_event.take();
        }
        self.entries.swap_remove(index).on_event
    }

    /// Offers the ports what they refused, and removes the dropped connections that are finished.
    pub(super) fn retry_note_ends(&mut self, now: Instant) {
        for entry in &mut self.entries {
            K::retry_note_ends(&mut entry.state, now);
        }
        // The app's function of a dropped one is gone already.
        self.entries.retain_mut(|entry| {
            let is_finished = entry.life == ConnectionLife::EndingNotes
                && K::is_finished_after_drop(&entry.state, now);
            if is_finished {
                K::give_up_after_drop(&mut entry.state);
            }
            !is_finished
        });
    }

    /// Lets the connections follow the configs that were set since the last time.
    pub(super) fn apply_configs(&mut self, clock: Clock) {
        let in_use = || self.entries.iter().filter(|entry| entry.is_in_use());
        let pending: Vec<_> = in_use()
            .filter_map(|entry| Some((entry.id, entry.cell.pending(&entry.config)?)))
            .collect();
        let reopens: Vec<_> = in_use()
            .filter_map(|entry| {
                let calls = entry.cell.pending_reopen(entry.applied_reopen_calls)?;
                Some((entry.id, calls))
            })
            .collect();
        if pending.is_empty() && reopens.is_empty() {
            return;
        }
        // What arrived before belongs to the ports as they were asked for.
        self.read_all_ports(clock);
        for (id, config) in pending {
            self.apply_config(id, config);
        }
        self.leave_to_reopen(&reopens);
    }

    /// Takes each connection that asked for it off its open ports, and lets what did not open be
    /// tried now, with short waits again. `reopens` has the number of each, and of its calls.
    fn leave_to_reopen(&mut self, reopens: &[(u64, u64)]) {
        let mut reopening = Vec::new();
        for &(id, calls) in reopens {
            let mut entries = self.entries.iter_mut();
            let Some(entry) = entries.find(|entry| entry.id == id) else {
                continue;
            };
            entry.applied_reopen_calls = calls;
            if entry.error.is_none() && entry.system_failure.is_none() {
                reopening.push(id);
            }
        }
        // A port that no other connection uses is closed with the others that are.
        for open in &mut self.open_ports {
            let mut users = self.entries.iter().filter(|e| e.is_using(&open.port));
            open.is_to_reopen = users.all(|user| reopening.contains(&user.id));
        }
        for entry in &mut self.entries {
            if !reopening.contains(&entry.id) {
                continue;
            }
            self.failed.retain(|port| !entry.accepts(port));
            entry.ports_not_opened.clear();
            entry.ports_failed.clear();
            if !entry.open_ports.is_empty() {
                K::end_sent_notes(&mut entry.state);
            }
            let left_open = self.open_ports.iter().filter(|open| !open.is_to_reopen);
            for open in left_open {
                entry.close(&open.port, None, true);
            }
        }
    }

    /// Takes a connection off the ports that `config` does not ask for. Those that it does, and
    /// does not have, are opened and told of as at the start.
    fn apply_config(&mut self, id: u64, config: K::Config) {
        let mut entries = self.entries.iter();
        let Some(index) = entries.position(|entry| entry.id == id) else {
            return;
        };
        let entry = &mut self.entries[index];
        let previous = entry.chosen_port.clone();
        entry.chosen_port = K::chosen_port(&config).cloned();
        entry.accepts_same_name = K::accepts_same_name(&config);
        // Before the app is told, so that its function finds the config applied.
        entry.config = config;
        if entry.chosen_port != previous {
            // It waits for another port from here on.
            entry.has_said_missing = false;
        }
        let identity = |chosen: &SavedPort| chosen.identity.clone();
        let is_another_device =
            entry.chosen_port.as_ref().map(identity) != previous.as_ref().map(identity);
        self.leave_ports_not_asked_for(index, is_another_device);
    }

    /// Lets each connection leave the open ports that are listed and that it asks for no more,
    /// as when the port that was saved is back.
    pub(super) fn leave_replaced_ports(&mut self, clock: Clock) {
        let is_leaving = |entry: &ConnectionEntry<K>| {
            let is_listed = |port: &Port| {
                let listed = entry.listed_ports.as_deref().unwrap_or_default();
                listed.iter().any(|listed| is_same(listed, port))
            };
            let mut open = entry.open_ports.iter();
            entry.is_in_use()
                && entry.error.is_none()
                && open.any(|open| is_listed(&open.port) && !entry.accepts(&open.port))
        };
        if !self.entries.iter().any(is_leaving) {
            return;
        }
        // What arrived before belongs to the ports that are left.
        self.read_all_ports(clock);
        for index in 0..self.entries.len() {
            if is_leaving(&self.entries[index]) {
                self.leave_ports_not_asked_for(index, false);
            }
        }
    }

    /// Takes the connection off the ports that it does not ask for, with the ends of what it sent
    /// to them. `is_another_device` says that it has been set to another one, so that ends that
    /// wait for a port that is gone are given up.
    fn leave_ports_not_asked_for(&mut self, index: usize, is_another_device: bool) {
        let entry = &mut self.entries[index];
        let ports_not_opened = std::mem::take(&mut entry.ports_not_opened);
        entry.ports_not_opened = ports_not_opened
            .into_iter()
            .filter(|(port, _)| entry.accepts(port))
            .collect();
        let ports_failed = std::mem::take(&mut entry.ports_failed);
        entry.ports_failed = ports_failed
            .into_iter()
            .filter(|(port, _)| entry.accepts(port))
            .collect();
        // Of equal devices, one that asks for one of them keeps one.
        let mut has_kept_one = false;
        let mut left_ports = Vec::new();
        for open in &entry.open_ports {
            let is_kept =
                entry.accepts(&open.port) && !(entry.chosen_port.is_some() && has_kept_one);
            has_kept_one |= is_kept;
            if !is_kept {
                left_ports.push(open.port.clone());
            }
        }
        if left_ports.is_empty() && !(entry.open_ports.is_empty() && is_another_device) {
            return;
        }
        // What stays for the old port is a connection of its own, as a dropped one is.
        let left_behind = K::leave_port(&mut entry.state).map(|state| {
            let config = entry.config.clone();
            let cell = Arc::new(ConnectionCell::new(config.clone()));
            let mut old = ConnectionEntry::new(config, cell, None, state);
            old.life = ConnectionLife::EndingNotes;
            old.open_ports = entry.open_ports.clone();
            // It offers the ends to the port that it left, and to no other.
            let left = old.open_ports.first();
            old.chosen_port = left.map(|open| SavedPort::from(&open.port));
            old.accepts_same_name = false;
            old
        });
        for port in left_ports {
            entry.close(&port, None, false);
        }
        if let Some(old) = left_behind {
            self.add(old);
        }
    }

    /// Tells each connection that has begun to wait for a port that is not listed, with `ports`
    /// listed.
    pub(super) fn report_missing(&mut self, ports: &[Port]) {
        for entry in &mut self.entries {
            // One with a config to apply does not wait for a port of the old one.
            if entry.is_config_pending() {
                continue;
            }
            let is_missing = entry.is_missing(ports);
            let is_new_wait = is_missing && !entry.has_said_missing;
            entry.has_said_missing = is_missing;
            if is_new_wait {
                entry.send(K::missing_event());
            }
        }
    }

    pub(super) fn next_note_end_retry(&self) -> Option<Instant> {
        let entries = self.entries.iter();
        entries
            .filter_map(|entry| K::next_note_end_retry(&entry.state))
            .min()
    }

    pub(super) fn add_losses(&mut self, connection_ids: &[u64], losses: Losses) {
        if losses == Losses::ZERO {
            return;
        }
        let entries = self.entries.iter_mut();
        for entry in entries.filter(|entry| connection_ids.contains(&entry.id)) {
            K::add_losses(&mut entry.state, losses);
            entry.publish();
        }
    }

    /// Gives the app what has arrived. Returns whether the thread has something to close. `clock`
    /// is the clock of the client.
    pub(super) fn read_all_ports(&mut self, clock: Clock) -> bool {
        for open in &self.open_ports {
            K::read(&open.port, &open.handle, &mut self.entries, clock);
        }
        let is_unused =
            |open: &OpenPort<K>| !self.entries.iter().any(|entry| entry.is_using(&open.port));
        let mut open = self.open_ports.iter();
        let has_unused_port = open.any(|open| K::is_closed(&open.handle) || is_unused(open));
        let mut entries = self.entries.iter();
        has_unused_port
            || entries.any(|entry| entry.error.is_some() && !entry.open_ports.is_empty())
    }

    /// Notes which ports are closed. The system takes a port that is gone off its list before it
    /// closes it, so a list that is read after this no longer has the ports noted as gone.
    pub(super) fn note_closed_ports(&mut self) {
        for open in &mut self.open_ports {
            open.was_closed_before_list = K::is_closed(&open.handle);
        }
    }

    /// Takes out the ports that no connection asks for, or that did not work when
    /// [`note_closed_ports`](Self::note_closed_ports) was called. One that is closed since then may
    /// be gone and still be in `ports`: the next look at the list takes it out.
    pub(super) fn close_ports(
        &mut self,
        ports: &[Port],
        clock: Clock,
        now: Instant,
    ) -> Vec<PortToClose<K>> {
        for entry in &mut self.entries {
            if entry.error.is_some() {
                entry.open_ports.clear();
            }
            let is_listed = |port: &Port| ports.iter().any(|listed| is_same(listed, port));
            entry.ports_not_opened.retain(|(port, _)| is_listed(port));
            entry.ports_failed.retain(|(port, _)| is_listed(port));
        }
        let all_open_ports = std::mem::take(&mut self.open_ports);
        let has_connection_for = |port: &Port| {
            let mut entries = self.entries.iter();
            entries.any(|entry| {
                let ports_to_open = entry.find_ports_to_use(ports, &all_open_ports, &self.failed);
                ports_to_open.contains(&port)
            })
        };
        let should_stay_open = |open: &OpenPort<K>| {
            let listed = ports.iter().find(|port| is_same(port, &open.port));
            // A port in another version of MIDI has to be opened again.
            listed.is_some_and(|port| {
                !open.is_to_reopen
                    && port.protocol == K::protocol(&open.handle)
                    && has_connection_for(port)
            })
        };
        let kept = all_open_ports.iter();
        let kept: Vec<_> = kept
            .map(|open| !open.was_closed_before_list && should_stay_open(open))
            .collect();
        let mut closed = Vec::new();
        for (open, is_kept) in all_open_ports.into_iter().zip(kept) {
            if is_kept {
                self.open_ports.push(open);
            } else {
                closed.push(open);
            }
        }
        // A port that is gone, or that nobody asks for any more, starts anew.
        self.failed.retain(|failed| {
            let mut entries = self.entries.iter();
            ports.iter().any(|port| is_same(port, failed))
                && entries.any(|entry| entry.error.is_none() && entry.accepts(failed))
        });
        let closed = closed.into_iter();
        closed
            .map(|open| self.close_port(open, ports, clock, now))
            .collect()
    }

    /// Records why one port is closed, and tells the connections that use it.
    fn close_port(
        &mut self,
        open: OpenPort<K>,
        ports: &[Port],
        clock: Clock,
        now: Instant,
    ) -> PortToClose<K> {
        // What came before the end belongs to the port.
        K::read(&open.port, &open.handle, &mut self.entries, clock);
        let is_listed = ports.iter().any(|port| is_same(port, &open.port));
        let failure = K::error(&open.handle);
        if let Some(failure) = failure.as_ref().filter(|_| is_listed) {
            if now.saturating_duration_since(open.opened_at) > MAX_RETRY_DELAY {
                // It has worked for long enough to begin with short waits again.
                self.failed.reset_retry_delay(&open.port);
            }
            // One that is gone for a moment is tried at once.
            let is_gone = matches!(failure, Error::NotFound(_));
            let failed = self.failed.add(&open.port, None, now);
            if is_gone && failed.retry_delay == RETRY_DELAY {
                failed.retry_at = now;
            }
        }
        let failure = failure.filter(|error| !matches!(error, Error::NotFound(_)));
        let mut connection_ids = Vec::new();
        for entry in &mut self.entries {
            if entry.close(&open.port, failure.as_ref(), false) {
                connection_ids.push(entry.id);
            }
        }
        PortToClose {
            connection_ids,
            handle: open.handle,
        }
    }

    /// Whether `port` is open.
    pub(super) fn has_open_port(&self, port: &Port) -> bool {
        self.open_ports.iter().any(|open| is_same(&open.port, port))
    }

    /// Returns the connections that use `port`, the dropped ones that still have ends to send too.
    fn find_users<'a>(
        &'a mut self,
        port: &'a Port,
    ) -> impl Iterator<Item = &'a mut ConnectionEntry<K>> {
        self.entries.iter_mut().filter(|entry| entry.is_using(port))
    }

    /// Ends what was sent to `port`, which the connections still use.
    pub(super) fn end_notes_sent_to(&mut self, port: &Port) {
        self.find_users(port)
            .for_each(|entry| K::end_sent_notes(&mut entry.state));
    }

    /// Whether `port` has refused ends that still wait.
    pub(super) fn has_unsent_note_ends(&mut self, port: &Port) -> bool {
        self.find_users(port)
            .any(|entry| K::has_waiting_note_ends(&entry.state))
    }

    /// Offers `port` the ends once more, and counts as lost what it refuses.
    pub(super) fn give_up_note_ends_sent_to(&mut self, port: &Port) {
        self.find_users(port)
            .for_each(|entry| K::give_up_note_ends(&mut entry.state));
    }

    /// Takes all open ports out.
    pub(super) fn take_open_handles(&mut self) -> Vec<K::Handle> {
        let open = std::mem::take(&mut self.open_ports);
        open.into_iter().map(|open| open.handle).collect()
    }

    /// Returns the ports to open now.
    pub(super) fn find_ports_to_open(&self, ports: &[Port], now: Instant) -> Vec<Port> {
        let has_to_wait = |port: &Port| self.failed.find_retry_time(port) > Some(now);
        let mut missing: Vec<Port> = Vec::new();
        for entry in &self.entries {
            for port in entry.find_ports_to_use(ports, &self.open_ports, &self.failed) {
                let is_open = self.open_ports.iter().any(|open| is_same(&open.port, port));
                if !is_open && !has_to_wait(port) && !missing.contains(port) {
                    missing.push(port.clone());
                }
            }
        }
        missing
    }

    /// Returns when a port has to be tried again.
    pub(super) fn next_retry_time(&self, ports: &[Port], now: Instant) -> Option<Instant> {
        let is_open = |port: &Port| self.open_ports.iter().any(|open| is_same(&open.port, port));
        let entries = self.entries.iter();
        let ports_to_open = entries
            .flat_map(|entry| entry.find_ports_to_use(ports, &self.open_ports, &self.failed));
        let missing = ports_to_open.filter(|port| !is_open(port));
        // One that has not failed is to be opened because another one failed, and is tried at once.
        missing
            .map(|port| self.failed.find_retry_time(port).unwrap_or(now))
            .min()
    }

    pub(super) fn add_open_port(&mut self, port: Port, handle: K::Handle, now: Instant) {
        self.failed.clear_open_error(&port);
        self.open_ports.push(OpenPort {
            port,
            handle,
            opened_at: now,
            was_closed_before_list: false,
            is_new: true,
            is_to_reopen: false,
        });
    }

    /// Remembers that the port could not be opened.
    pub(super) fn add_failure(&mut self, port: &Port, error: Error, now: Instant) {
        self.failed.add(port, Some(error), now);
    }

    /// Tells each connection of the ports that it asks for, and does not know to be open or not to
    /// open.
    pub(super) fn notify_connections(&mut self, ports: &[Port], clock: Clock) {
        for open_index in 0..self.open_ports.len() {
            let is_new = std::mem::take(&mut self.open_ports[open_index].is_new);
            for index in 0..self.entries.len() {
                let open = &self.open_ports[open_index];
                let entry = &self.entries[index];
                let ports_to_open = entry.find_ports_to_use(ports, &self.open_ports, &self.failed);
                let is_port_of_entry = ports_to_open.iter().any(|port| is_same(port, &open.port));
                if !is_port_of_entry || entry.is_using(&open.port) {
                    continue;
                }
                let known_losses = if is_new {
                    Losses::ZERO
                } else {
                    // What came before is not for this connection.
                    K::read(&open.port, &open.handle, &mut self.entries, clock)
                };
                self.entries[index].mark_port_open(&open.port, &open.handle, known_losses);
            }
        }
        for (port, error) in self.failed.open_errors() {
            for entry in &mut self.entries {
                // One that has found another device does not try this one any more.
                let has_found = entry.chosen_port.is_some() && !entry.open_ports.is_empty();
                if entry.accepts(port) && !has_found {
                    entry.report_not_opened(port, error);
                }
            }
        }
    }

    /// Tells all connections that the system has failed. Their ports are closed before.
    pub(super) fn end_connections(&mut self, error: &Error) {
        for entry in &mut self.entries {
            entry.send(K::ended_event(error.clone()));
            K::give_up_note_ends(&mut entry.state);
            entry.error.get_or_insert_with(|| error.clone());
        }
    }
}

impl<K: PortKind> ConnectionEntry<K> {
    pub(crate) fn new(
        config: K::Config,
        cell: Arc<ConnectionCell<K::Config>>,
        on_event: Option<EventFunction<K>>,
        state: K::ConnectionState,
    ) -> Self {
        let chosen_port = K::chosen_port(&config).cloned();
        let accepts_same_name = K::accepts_same_name(&config);
        Self {
            // The table gives the number.
            id: 0,
            chosen_port,
            accepts_same_name,
            config,
            cell,
            listed_ports: None,
            system_failure: None,
            on_event,
            life: ConnectionLife::InUse,
            open_ports: Vec::new(),
            ports_not_opened: Vec::new(),
            ports_failed: Vec::new(),
            applied_reopen_calls: 0,
            has_said_missing: false,
            error: None,
            state,
        }
    }

    pub(crate) fn set_function(&mut self, on_event: EventFunction<K>) {
        self.on_event = Some(on_event);
    }

    /// Whether the app still has it. One that it has dropped takes no config and no new port.
    fn is_in_use(&self) -> bool {
        self.life == ConnectionLife::InUse && !self.cell.is_dropped()
    }

    pub(super) fn is_config_pending(&self) -> bool {
        self.cell.pending(&self.config).is_some()
    }

    /// Whether it names a port that is not among `ports`, of which it has none open. It is
    /// what both [`InputEvent::Missing`](crate::InputEvent::Missing) and
    /// [`ConnectionState::Lost`] with no error go by.
    fn is_missing(&self, ports: &[Port]) -> bool {
        let is_listed = || {
            let mut listed = ports.iter();
            listed.any(|port| K::has_direction(port.direction) && self.accepts(port))
        };
        self.chosen_port.is_some() && !is_listed()
    }

    /// Writes what the app reads.
    pub(super) fn publish(&self) {
        let open_ports = self.open_ports.iter().map(|open| open.port.clone());
        let reading = Reading {
            state: self.current_state(),
            open_ports: open_ports.collect(),
            ports_not_opened: self.ports_not_opened.clone(),
            error: self.error.clone().or_else(|| self.system_failure.clone()),
            losses: K::losses(&self.state),
        };
        self.cell
            .write(self.config.clone(), self.applied_reopen_calls, reading);
    }

    /// Returns where the connection is, with the config applied.
    fn current_state(&self) -> ConnectionState {
        if let Some(error) = self.error.as_ref().or(self.system_failure.as_ref()) {
            return ConnectionState::Ended(error.clone());
        }
        // First, as a port that the program publishes can open before the system has listed its own.
        if !self.open_ports.is_empty() {
            return ConnectionState::Running;
        }
        let Some(ports) = &self.listed_ports else {
            return ConnectionState::Opening;
        };
        if self.is_missing(ports) {
            return ConnectionState::Lost(None);
        }
        // Why each port that it asks for does not work, if none of them is still to be tried.
        let mut failure = None;
        let listed = ports
            .iter()
            .filter(|port| K::has_direction(port.direction) && self.accepts(port));
        for port in listed {
            let mut known = self.ports_not_opened.iter().chain(&self.ports_failed);
            let Some((_, error)) = known.find(|(other, _)| is_same(other, port)) else {
                return ConnectionState::Opening;
            };
            failure.get_or_insert_with(|| error.clone());
        }
        // Without a failure, it asks for all ports and there are none.
        failure.map_or(ConnectionState::Running, |error| {
            ConnectionState::Lost(Some(error))
        })
    }

    /// Writes what the app reads, so that it says what `event` says, and calls the app's function,
    /// unless the connection has ended.
    pub(super) fn send(&mut self, event: K::Event) {
        if self.error.is_none() {
            self.publish();
            self.deliver(event);
        }
    }

    /// Calls the app's function with an event that changes nothing that it can read, such as a
    /// packet.
    pub(super) fn deliver(&mut self, event: K::Event) {
        if self.error.is_none()
            && !self.cell.is_dropped()
            && let Some(on_event) = &mut self.on_event
            && in_function(|| catch(|| on_event.with_mut(|on_event| on_event(event))).is_err())
        {
            // The thread closes the ports that no other connection asks for.
            self.error = Some(Error::Panicked);
            K::give_up_note_ends(&mut self.state);
            K::detach(&mut self.state, false);
            self.publish();
        }
    }

    /// Whether it has been told that the port is open, and still uses it.
    pub(super) fn is_using(&self, port: &Port) -> bool {
        let mut known = self.open_ports.iter();
        self.error.is_none() && known.any(|known| is_same(&known.port, port))
    }

    /// Whether it asks for this port.
    fn accepts(&self, port: &Port) -> bool {
        match self.find_identity_to_use() {
            Some(identity) => *identity == port.identity,
            // All ports are those of the system: a program does not hear itself by asking for all.
            None => !matches!(port.identity, OsPortIdentity::Published(_)),
        }
    }

    /// Returns the identity of the ports that it asks for now, or `None` for all of them: the
    /// saved one, or that of the port of the saved name that takes its place.
    fn find_identity_to_use(&self) -> Option<&OsPortIdentity> {
        let chosen = self.chosen_port.as_ref()?;
        let listed = self.listed_ports.as_deref();
        let same_name = listed.filter(|_| self.accepts_same_name).and_then(|ports| {
            match chosen.find(ports, K::DIRECTION)? {
                PortMatch::SameName(port) => Some(port),
                // One that is open stays, when another of its name comes.
                PortMatch::Ambiguous(ports) => ports.into_iter().find(|port| self.is_using(port)),
                _ => None,
            }
        });
        Some(same_name.map_or(&chosen.identity, |port| &port.identity))
    }

    /// Returns which of `ports` have to be open for it.
    fn find_ports_to_use<'a>(
        &self,
        ports: &'a [Port],
        open: &[OpenPort<K>],
        failed: &FailedPorts,
    ) -> Vec<&'a Port> {
        if self.error.is_some() {
            return Vec::new();
        }
        let mut ports_to_use: Vec<_> = ports.iter().filter(|port| self.accepts(port)).collect();
        if self.chosen_port.is_some() {
            // Of equal devices, the one that is open stays. Else it is one that another connection
            // has, or the next to try. One that has not failed comes first.
            let is_known = |port: &Port| {
                self.open_ports
                    .iter()
                    .any(|known| is_same(&known.port, port))
            };
            let is_open = |port: &Port| {
                let mut open = open.iter();
                open.any(|open| !K::is_closed(&open.handle) && is_same(&open.port, port))
            };
            let best = ports_to_use.iter().copied().min_by_key(|port| {
                (
                    !is_known(port),
                    !is_open(port),
                    failed.find_retry_time(port),
                )
            });
            ports_to_use.clear();
            ports_to_use.extend(best);
        }
        ports_to_use
    }

    fn mark_port_open(&mut self, port: &Port, handle: &K::Handle, known_losses: Losses) {
        let is_only_one = self.chosen_port.is_some();
        self.ports_not_opened
            .retain(|(other, _)| !is_only_one && !is_same(other, port));
        self.ports_failed
            .retain(|(other, _)| !is_only_one && !is_same(other, port));
        self.open_ports.push(ReportedOpenPort {
            port: port.clone(),
            known_losses,
        });
        K::attach(&mut self.state, handle, known_losses);
        self.send(K::opened_event(port.clone()));
    }

    fn report_not_opened(&mut self, port: &Port, error: &Error) {
        if !self
            .ports_not_opened
            .iter()
            .any(|(other, _)| is_same(other, port))
        {
            self.ports_not_opened.push((port.clone(), error.clone()));
            self.send(K::not_opened_event(port.clone(), error.clone()));
        }
    }

    /// Says that the port is closed, if it was open for this connection, and returns whether it
    /// was. `is_port_left_open` is as for [`PortKind::detach`].
    fn close(&mut self, port: &Port, error: Option<&Error>, is_port_left_open: bool) -> bool {
        let mut open = self.open_ports.iter();
        let Some(index) = open.position(|open| is_same(&open.port, port)) else {
            return false;
        };
        let known = self.open_ports.remove(index);
        if let Some(error) = error {
            self.ports_failed.push((known.port.clone(), error.clone()));
        }
        K::detach(&mut self.state, is_port_left_open);
        self.send(K::closed_event(known.port, error.cloned()));
        true
    }
}
