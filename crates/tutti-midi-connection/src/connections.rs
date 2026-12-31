//! What is connected, and the opening and closing of the ports, by a thread or, in a web page, by
//! a timer.
//!
//! Inputs and outputs are each a [`PortsAndConnections`] under a lock of its own, and follow the
//! same rules: see `ports_and_connections`. What differs is in `inputs` and `outputs`, as their
//! [`PortKind`].

mod connection_cell;
mod failed_ports;
mod inputs;
mod note_end_retry;
mod outgoing;
mod outputs;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod page_timer;
mod ports_and_connections;
mod progress;
mod published_ports;
#[cfg(all(test, not(all(target_arch = "wasm32", target_os = "unknown"))))]
mod step_tests;

use std::cell::Cell;
use std::sync::{Arc, OnceLock, Weak, mpsc};
use std::time::Duration;

use tutti_midi_os::tutti_midi_time::Clock;
use tutti_midi_os::tutti_units::Seconds;
use tutti_midi_os::{Client, Error, Event, Port};
use tutti_rt_lock::Mutex;
use tutti_rt_notify::{Notifier, NotifierList};
use tutti_rt_panic::catch;
use web_time::Instant;

use crate::page_local::PageLocal;
use crate::ready::PortsReady;
use note_end_retry::GIVE_UP_NOTE_ENDS_AFTER;
use published_ports::PublishedPort;
pub(crate) use published_ports::PublishedPorts;

pub(crate) use connection_cell::{ConnectionCell, PortChoice};
pub(crate) use inputs::InputPorts;
use outputs::{OpenOutputPorts, is_sending};
pub(crate) use outputs::{OutputPorts, SendRoute, call_without_functions};
pub(crate) use ports_and_connections::{
    BoxedFunction, ConnectionEntry, PortKind, PortsAndConnections,
};
use ports_and_connections::{PortToClose, is_same};
pub(crate) use progress::ThreadProgress;

/// How much longer than the thread offers ends a close of a published port waits for it, to guard
/// against a thread that does not come to them.
const THREAD_DELAY_ALLOWANCE: Duration = Duration::from_millis(500);

/// When [`Connections::step`] is to be called again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NextStep {
    /// At this time, or when woken before it.
    At(Instant),
    /// Nothing is due: when woken.
    WhenWoken,
    /// All ports are closed: never.
    Closed,
}

/// What [`Connections::step`] keeps from one call to the next.
#[derive(Default)]
struct StepState {
    has_notified_failure: bool,
    /// Whether it has seen that it is stopped.
    is_closing: bool,
}

/// Returns `time` moved by `offset`, later if it is above zero. A move to a time that the clock
/// cannot say leaves it.
fn offset_time(time: Instant, offset: Seconds) -> Instant {
    let Ok(by) = Duration::try_from_secs_f64(offset.get().abs()) else {
        return time;
    };
    let moved = if offset < Seconds::ZERO {
        time.checked_sub(by)
    } else {
        time.checked_add(by)
    };
    moved.unwrap_or(time)
}

thread_local! {
    static IS_IN_FUNCTION: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread is in a function of the app, around which a lock of this crate may be
/// taken, or is dropping what one captured. What waits for such a lock, or for the thread of
/// `Ports`, must not do so here.
pub(crate) fn is_in_function() -> bool {
    IS_IN_FUNCTION.get()
}

/// Calls `function` as [`is_in_function`] says. It must not panic.
fn in_function<R>(function: impl FnOnce() -> R) -> R {
    let was_in_function = IS_IN_FUNCTION.replace(true);
    let result = function();
    IS_IN_FUNCTION.set(was_in_function);
    result
}

pub(crate) struct Connections {
    /// The client, and its clock. The client is weak because it holds the function that uses
    /// this.
    client: OnceLock<(Weak<PageLocal<Client>>, Clock)>,
    /// The functions of the app run while one of these is locked, so that none runs after its
    /// connection is dropped. No port is opened or closed meanwhile, because the system can take
    /// long for it. They are apart, so that what arrives does not wait for an output's function.
    inputs: Mutex<PortsAndConnections<InputPorts>>,
    outputs: Mutex<PortsAndConnections<OutputPorts>>,
    open_output_ports: OpenOutputPorts,
    /// The ports that the program has published. Its lock is taken after that of a table.
    pub(crate) published: PublishedPorts,
    /// Those to notify when the list of ports changes.
    port_list_notifiers: NotifierList,
    /// The list of ports as the last step saw it.
    listed_ports: Mutex<Vec<Port>>,
    progress: Arc<ThreadProgress>,
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    page_timer: page_timer::PageTimer,
}

impl Connections {
    pub(crate) fn new() -> Self {
        Self {
            client: OnceLock::new(),
            inputs: Mutex::new(PortsAndConnections::default()),
            outputs: Mutex::new(PortsAndConnections::default()),
            open_output_ports: OpenOutputPorts::default(),
            published: PublishedPorts::default(),
            port_list_notifiers: NotifierList::new(),
            listed_ports: Mutex::new(Vec::new()),
            progress: Arc::default(),
            #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
            page_timer: Default::default(),
        }
    }

    pub(crate) fn set_client(&self, client: Weak<PageLocal<Client>>, clock: Clock) {
        let _ = self.client.set((client, clock));
    }

    /// Returns the clock of the client.
    pub(crate) fn clock(&self) -> Clock {
        let (_, clock) = self
            .client
            .get()
            .expect("it is set before a connection is made");
        *clock
    }

    pub(crate) fn add_connection<K: PortKind>(&self, entry: ConnectionEntry<K>) -> u64 {
        let id = K::table(self).lock().add(entry);
        self.wake();
        id
    }

    /// Removes a connection that the app drops. Its function is not called after this returns,
    /// except that a call that runs on another thread finishes, if this is itself in a function.
    pub(crate) fn remove_connection<K: PortKind>(&self, id: u64, cell: &ConnectionCell<K::Config>) {
        if is_in_function() || !self.is_on_page_thread() {
            // The table may be locked around this call, or the function is out of reach from this
            // thread of a page. So the thread, or the page, removes it.
            cell.mark_dropped();
            self.wake();
            return;
        }
        let on_event = K::table(self).lock().remove(id);
        // What the app's function holds can run any code when it is dropped, so no lock is held.
        drop(on_event);
        self.wake();
    }

    /// Whether this thread can reach what stays on the thread that opened the ports: always,
    /// but in a web page with threads.
    pub(crate) fn is_on_page_thread(&self) -> bool {
        let client = self.client.get().and_then(|(client, _)| client.upgrade());
        client.is_none_or(|client| client.with(|_| ()).is_some())
    }

    /// Returns the ports that the last step saw.
    pub(crate) fn last_listed_ports(&self) -> Vec<Port> {
        self.listed_ports.lock().clone()
    }

    /// Returns why the system failed, as far as it has been seen.
    pub(crate) fn system_failure(&self) -> Option<Error> {
        self.progress.system_failure()
    }

    /// Removes the connections that were dropped in a function.
    fn remove_dropped<K: PortKind>(&self) {
        let functions = K::table(self).lock().remove_dropped();
        // What they captured may drop connections and `Ports`, on the thread of `Ports`.
        for function in functions {
            in_function(|| {
                let _ = catch(|| drop(function));
            });
        }
    }

    /// Gives the app what has arrived. The client calls it when something has, and when a port
    /// fails.
    ///
    /// It wakes the thread only for more than packets, as those can come all the time.
    pub(crate) fn read_client(&self) {
        // A port that fails while it is sent to makes this call on the sender's thread, which can
        // be inside a function of the app that runs under a lock of this crate. So it takes none.
        if is_sending() {
            self.wake();
            return;
        }
        // Before that, nothing is open, and the thread looks at the client first.
        let Some((client, clock)) = self.client.get() else {
            return;
        };
        let has_events = client
            .upgrade()
            .and_then(|client| client.with(|client| self.take_events(client)))
            .unwrap_or(false);
        let must_close = self.read_inputs(*clock);
        if has_events || must_close || self.open_output_ports.has_closed_port() {
            self.wake();
        }
    }

    /// Gives the input connections what has arrived at their ports. Returns whether there is
    /// something to close.
    fn read_inputs(&self, clock: Clock) -> bool {
        let mut inputs = self.inputs.lock();
        let must_close = inputs.read_all_ports(clock);
        self.published
            .discard_unread_arrivals(|port| inputs.has_open_port(port));
        must_close
    }

    /// Removes a port that the program has published: its notes are ended, the connections leave
    /// it, and then this returns. It does not wait in a function of a connection, which the
    /// thread may be waiting for, nor longer than the ends are offered.
    pub(crate) fn remove_published_port(&self, port: &Port) {
        let (on_removed, removed) = mpsc::channel::<()>();
        let is_in_function = is_in_function();
        // Here and not only on the thread, so that the ends go out even while that is busy.
        let outputs = if is_in_function {
            self.outputs.try_lock()
        } else {
            Some(self.outputs.lock())
        };
        let give_up_at = Instant::now() + GIVE_UP_NOTE_ENDS_AFTER;
        self.published
            .begin_removal(port.id, give_up_at, on_removed);
        if let Some(mut outputs) = outputs {
            outputs.end_notes_sent_to(port);
        }
        self.wake();
        // A page has one thread, so nobody would end the wait.
        let is_on_page = cfg!(all(target_arch = "wasm32", target_os = "unknown"));
        if !is_in_function && !is_on_page {
            // Nothing is sent: the wait is over when the port's entry is dropped, or in time.
            let _ = removed.recv_timeout(GIVE_UP_NOTE_ENDS_AFTER + THREAD_DELAY_ALLOWANCE);
        }
        // Not waited for, or the thread has not come to it in time.
        if let Some(removed_port) = self.published.remove(port.id) {
            if let Some(mut outputs) = self.outputs.try_lock() {
                outputs.give_up_note_ends_sent_to(port);
            }
            drop(removed_port);
        }
    }

    /// Goes on with the removal of the published ports that the app closes. Each leaves the list
    /// once the ends of its notes are sent, or once it is time to give them up. Returns those,
    /// which are to be dropped once the connections have left them, and when to give up next.
    fn remove_closed_ports(&self, now: Instant) -> (Vec<PublishedPort>, Option<Instant>) {
        let mut outputs = self.outputs.lock();
        let mut removed = Vec::new();
        let mut next_give_up: Option<Instant> = None;
        for (port, give_up_at, is_up) in self.published.removals() {
            if is_up && now < give_up_at && outputs.has_unsent_note_ends(&port) {
                next_give_up = next_give_up.into_iter().chain([give_up_at]).min();
            } else {
                outputs.give_up_note_ends_sent_to(&port);
                removed.extend(self.published.remove(port.id));
            }
        }
        (removed, next_give_up)
    }

    /// Returns the ports that connections can open: the system's, and the program's published
    /// ones.
    fn add_published_ports(&self, mut ports: Vec<Port>) -> Vec<Port> {
        ports.extend(self.published.list());
        ports
    }

    /// Takes the events of the client, and returns whether the thread has to look at it.
    fn take_events(&self, client: &Client) -> bool {
        let mut has_events = false;
        while let Some(event) = client.next_event() {
            has_events = true;
            if event == Event::Ready {
                self.progress.set_ready(Ok(()));
            }
        }
        if let Some(error) = client.error() {
            // At once, so that no one who asks now is told that the ports are listed.
            self.progress.set_ready(Err(error));
            return true;
        }
        has_events
    }

    /// Lets the thread, or the timer of a page, look at the ports.
    pub(crate) fn wake(&self) {
        self.progress.wake();
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        self.page_timer.step_at(Instant::now());
    }

    pub(crate) fn add_change_notifier(&self, notifier: Notifier) {
        self.port_list_notifiers.add(notifier);
    }

    fn notify_port_list_change(&self) {
        self.port_list_notifiers.notify();
    }

    /// Stops the thread, and waits until it has closed the ports, for at most `timeout`.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(crate) fn stop(&self, timeout: Duration) {
        self.progress.stop(timeout);
    }

    /// Lets the steps close the ports. In a page nothing can be waited for.
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    pub(crate) fn stop(&self) {
        self.progress.stop();
        self.wake();
    }

    /// Says that the thread holds nothing any more.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(crate) fn mark_thread_ended(&self) {
        self.progress.mark_thread_ended();
    }

    pub(crate) fn ready(&self) -> PortsReady {
        PortsReady::new(Arc::clone(&self.progress))
    }

    /// Opens and closes ports until it is stopped.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(crate) fn run(&self, client: &Client) {
        let mut state = StepState::default();
        loop {
            let until = match self.step(client, &mut state, Instant::now) {
                NextStep::At(time) => Some(time),
                NextStep::WhenWoken => None,
                NextStep::Closed => return,
            };
            self.progress.wait_for_change(until, state.is_closing);
        }
    }

    /// Does what there is to do, and returns when to be called again if nothing changes before.
    /// It does not wait for anything but the system.
    /// `now` is asked again after each call of the system that can take long.
    fn step(&self, client: &Client, state: &mut StepState, now: impl Fn() -> Instant) -> NextStep {
        state.is_closing |= self.progress.is_stopped();
        if state.is_closing {
            return self.step_to_close(now());
        }
        let clock = self.clock();
        self.take_events(client);
        // Before the list is read, so that one that is ready by now is in it.
        let was_ready = self.progress.is_ready();
        self.inputs.lock().note_closed_ports();
        self.outputs.lock().note_closed_ports();
        let ports = client.ports();
        let mut listed_ports = self.listed_ports.lock();
        let has_changed = ports != *listed_ports;
        if has_changed {
            listed_ports.clone_from(&ports);
        }
        drop(listed_ports);
        if has_changed {
            self.notify_port_list_change();
        }
        if !ports.is_empty() {
            // `Ready` is lost if the client's queue is too short for all events before it.
            self.progress.set_ready(Ok(()));
        }
        // Until then, no port is missing.
        let is_listed = was_ready || !ports.is_empty();
        // Before the ports are looked at, so that one that is no longer used is closed now.
        self.remove_dropped::<InputPorts>();
        self.remove_dropped::<OutputPorts>();
        let note_ends_at = now();
        self.outputs.lock().retry_note_ends(note_ends_at);
        // Dropped at the end of the step, when the connections have left them.
        let (_removed_ports, next_give_up) = self.remove_closed_ports(now());
        // After the ports, so that a failure in between is seen.
        let next_step = if let Some(error) = client.error() {
            // First, so that a function that is told of the end does not wait for it.
            self.progress.set_ready(Err(error.clone()));
            self.end_connections::<InputPorts>(&error, clock, now());
            self.end_connections::<OutputPorts>(&error, clock, now());
            if !state.has_notified_failure {
                state.has_notified_failure = true;
                self.notify_port_list_change();
            }
            None
        } else {
            let next_input =
                self.update_ports::<InputPorts>(client, ports.clone(), is_listed, clock, &now);
            let next_output = if client.error().is_some() {
                Some(now())
            } else {
                self.update_ports::<OutputPorts>(client, ports, is_listed, clock, &now)
            };
            // What arrived while no connection had a published port open.
            self.read_inputs(clock);
            let next_note_end = self.outputs.lock().next_note_end_retry();
            let next_times = next_input.into_iter().chain(next_output);
            next_times.chain(next_note_end).min()
        };
        let next_step = next_step.into_iter().chain(next_give_up).min();
        next_step.map_or(NextStep::WhenWoken, NextStep::At)
    }

    /// [`step`](Self::step) once it is stopped. No connection is left then but the dropped ones
    /// that still have ends to send, and each of those gives up in a bounded time: they go on
    /// being offered before the ports are closed.
    fn step_to_close(&self, now: Instant) -> NextStep {
        self.remove_dropped::<InputPorts>();
        self.remove_dropped::<OutputPorts>();
        let mut outputs = self.outputs.lock();
        outputs.retry_note_ends(now);
        let next_note_end = outputs.next_note_end_retry();
        drop(outputs);
        if let Some(time) = next_note_end {
            return NextStep::At(time);
        }
        self.close_all_ports::<InputPorts>();
        self.close_all_ports::<OutputPorts>();
        NextStep::Closed
    }

    /// Closes the ports that are gone and opens those that are missing. Returns when to look
    /// again, if nothing changes before. `is_listed` says whether the system has listed its ports.
    fn update_ports<K: PortKind>(
        &self,
        client: &Client,
        mut ports: Vec<Port>,
        is_listed: bool,
        clock: Clock,
        now: &impl Fn() -> Instant,
    ) -> Option<Instant> {
        // After `is_listed`, which is about the system's ports.
        ports = self.add_published_ports(ports);
        if client.error().is_some() {
            // The failure took the published ports off their list. They are not missing: the next
            // look at the client ends all connections, and says why.
            return Some(now());
        }
        ports.retain(|port| K::has_direction(port.direction));
        let mut table = K::table(self).lock();
        table.set_listed_ports(is_listed.then_some(ports.as_slice()));
        // Before the ports are looked at, so that they follow what the app has set.
        table.apply_configs(clock);
        // Those for which the saved port is back.
        table.leave_replaced_ports(clock);
        let ports_to_close = table.close_ports(&ports, clock, now());
        // After the `Closed` of one that is gone, and before the slow opening of others.
        if is_listed {
            table.report_missing(&ports);
        }
        // Not only with an event, and before the slow opening of others.
        table.publish_all();
        let to_open = table.find_ports_to_open(&ports, now());
        drop(table);
        // The old ones first, and not under the lock.
        self.close_ports::<K>(ports_to_close);
        for port in to_open {
            if self.progress.is_stopped() {
                return None;
            }
            let opened =
                catch(|| K::open_port(self, client, &port)).unwrap_or(Err(Error::Panicked));
            if client.error().is_some() {
                // The next look at the client ends all connections, and says why.
                return Some(now());
            }
            let listed = self.add_published_ports(client.ports());
            let is_gone = !listed.iter().any(|listed| is_same(listed, &port));
            if is_gone && matches!(opened, Ok(_) | Err(Error::NotFound(_))) {
                // Its number belongs to another device by now, and that one was opened, or a
                // published port has been removed. The change wakes the thread again.
                if let Ok(handle) = opened {
                    K::discard(handle);
                }
                continue;
            }
            let mut table = K::table(self).lock();
            match opened {
                Ok(handle) => table.add_open_port(port, handle, now()),
                Err(error) => table.add_failure(&port, error, now()),
            }
            table.notify_connections(&ports, clock);
            // The next port can take long to open.
            table.read_all_ports(clock);
        }
        let mut table = K::table(self).lock();
        table.notify_connections(&ports, clock);
        // The system may have delivered since before the port was in the list, without a call that
        // could read it. Or a function has panicked in the meantime.
        if table.read_all_ports(clock) {
            return Some(now());
        }
        table.next_retry_time(&ports, now())
    }

    /// Closes ports that have been taken out of their table, with no lock taken.
    fn close_ports<K: PortKind>(&self, closed: Vec<PortToClose<K>>) {
        for closed in closed {
            let (connection_ids, handle) = closed.into_parts();
            let losses = K::close(handle);
            K::table(self).lock().add_losses(&connection_ids, losses);
        }
    }

    /// Ends all connections because the system has failed.
    fn end_connections<K: PortKind>(&self, error: &Error, clock: Clock, now: Instant) {
        let mut table = K::table(self).lock();
        // First, so that what closes now reads as ended.
        table.set_system_failure(error);
        let closed = table.close_ports(&[], clock, now);
        table.end_connections(error);
        drop(table);
        self.close_ports::<K>(closed);
    }

    /// Closes all ports, as it stops. No connection is left then.
    fn close_all_ports<K: PortKind>(&self) {
        let handles = K::table(self).lock().take_open_handles();
        for handle in handles {
            K::close(handle);
        }
    }
}
