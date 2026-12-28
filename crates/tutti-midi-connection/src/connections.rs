//! What is connected, and the thread that opens and closes the ports.
//!
//! Inputs and outputs are each a [`PortsAndConnections`] under a lock of its own, and follow the
//! same rules: see `ports_and_connections`. What differs is in `inputs` and `outputs`, as their
//! [`PortKind`].

mod connection_cell;
mod failed_ports;
mod inputs;
mod note_end_retry;
mod outputs;
mod ports_and_connections;
mod progress;

use std::cell::Cell;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use tutti_midi_os::tutti_midi_time::Clock;
use tutti_midi_os::tutti_units::Seconds;
use tutti_midi_os::{Client, Error, Event, Port};
use tutti_rt_lock::Mutex;
use tutti_rt_notify::Notifier;
use tutti_rt_panic::catch;
use web_time::Instant;

use crate::ready::PortsReady;

pub(crate) use connection_cell::{ConnectionCell, PortChoice};
pub(crate) use inputs::InputPorts;
use outputs::{OpenOutputPorts, is_sending};
pub(crate) use outputs::{OutputPorts, SendRoute};
pub(crate) use ports_and_connections::{ConnectionEntry, PortKind, PortsAndConnections};
use ports_and_connections::{PortToClose, is_same};
pub(crate) use progress::ThreadProgress;

/// How long [`Connections::step`] lets pass before it is called again if nothing is due. A change
/// wakes the one who calls it before.
const IDLE_STEP_INTERVAL: Duration = Duration::from_secs(60);

/// What [`Connections::step`] keeps from one call to the next.
#[derive(Default)]
struct StepState {
    last_listed_ports: Vec<Port>,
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
    client: OnceLock<(Weak<Client>, Clock)>,
    /// The functions of the app run while one of these is locked, so that none runs after its
    /// connection is dropped. No port is opened or closed meanwhile, because the system can take
    /// long for it. They are apart, so that what arrives does not wait for an output's function.
    inputs: Mutex<PortsAndConnections<InputPorts>>,
    outputs: Mutex<PortsAndConnections<OutputPorts>>,
    open_output_ports: OpenOutputPorts,
    /// Those to notify when the list of ports changes.
    port_list_notifiers: Mutex<Vec<Notifier>>,
    progress: Arc<ThreadProgress>,
}

impl Connections {
    pub(crate) fn new() -> Self {
        Self {
            client: OnceLock::new(),
            inputs: Mutex::new(PortsAndConnections::default()),
            outputs: Mutex::new(PortsAndConnections::default()),
            open_output_ports: OpenOutputPorts::default(),
            port_list_notifiers: Mutex::new(Vec::new()),
            progress: Arc::default(),
        }
    }

    pub(crate) fn set_client(&self, client: Weak<Client>, clock: Clock) {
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
        if is_in_function() {
            // The table may be locked around this call, so the thread removes it.
            cell.mark_dropped();
            self.wake();
            return;
        }
        let on_event = K::table(self).lock().remove(id);
        // What the app's function holds can run any code when it is dropped, so no lock is held.
        drop(on_event);
        self.wake();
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
            .is_some_and(|client| self.take_events(&client));
        let must_close = self.inputs.lock().read_all_ports(*clock);
        if has_events || must_close || self.open_output_ports.has_closed_port() {
            self.wake();
        }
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

    /// Lets the thread look at the ports.
    pub(crate) fn wake(&self) {
        self.progress.wake();
    }

    pub(crate) fn add_change_notifier(&self, notifier: Notifier) {
        let mut port_list_notifiers = self.port_list_notifiers.lock();
        port_list_notifiers.retain(|notifier| !notifier.is_closed());
        port_list_notifiers.push(notifier);
    }

    fn notify_port_list_change(&self) {
        let mut port_list_notifiers = self.port_list_notifiers.lock();
        port_list_notifiers.retain(|notifier| !notifier.is_closed());
        port_list_notifiers.iter().for_each(Notifier::notify);
    }

    /// Stops the thread, and waits until it has closed the ports, for at most `timeout`.
    pub(crate) fn stop(&self, timeout: Duration) {
        self.progress.stop(timeout);
    }

    /// Says that the thread holds nothing any more.
    pub(crate) fn mark_thread_ended(&self) {
        self.progress.mark_thread_ended();
    }

    pub(crate) fn ready(&self) -> PortsReady {
        PortsReady::new(Arc::clone(&self.progress))
    }

    /// Opens and closes ports until it is stopped.
    pub(crate) fn run(&self, client: &Client) {
        let mut state = StepState::default();
        while let Some(next_step) = self.step(client, &mut state, Instant::now) {
            self.progress.wait_for_change(next_step, state.is_closing);
        }
    }

    /// Does what there is to do, and returns when to be called again if nothing changes before,
    /// or `None` once all ports are closed. It does not wait for anything but the system.
    /// `now` is asked again after each call of the system that can take long.
    fn step(
        &self,
        client: &Client,
        state: &mut StepState,
        now: impl Fn() -> Instant,
    ) -> Option<Instant> {
        state.is_closing |= self.progress.is_stopped();
        if state.is_closing {
            return self.step_to_close(now());
        }
        let clock = self.clock();
        self.take_events(client);
        // Before the list is read, so that one that is ready by now is in it.
        let was_ready = self.progress.is_ready();
        let ports = client.ports();
        if ports != state.last_listed_ports {
            state.last_listed_ports.clone_from(&ports);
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
        self.outputs.lock().retry_note_ends(now());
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
            let next_note_end = self.outputs.lock().next_note_end_retry();
            let next_times = next_input.into_iter().chain(next_output);
            next_times.chain(next_note_end).min()
        };
        Some(next_step.unwrap_or_else(|| now() + IDLE_STEP_INTERVAL))
    }

    /// [`step`](Self::step) once it is stopped. No connection is left then but the dropped ones
    /// that still have ends to send, and each of those gives up in a bounded time: they go on
    /// being offered before the ports are closed.
    fn step_to_close(&self, now: Instant) -> Option<Instant> {
        self.remove_dropped::<InputPorts>();
        self.remove_dropped::<OutputPorts>();
        let mut outputs = self.outputs.lock();
        outputs.retry_note_ends(now);
        let next_note_end = outputs.next_note_end_retry();
        drop(outputs);
        if next_note_end.is_none() {
            self.close_all_ports::<InputPorts>();
            self.close_all_ports::<OutputPorts>();
        }
        next_note_end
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
            if opened.is_ok() && !client.ports().iter().any(|listed| is_same(listed, &port)) {
                // Its number belongs to another device by now, and that one was opened. The change
                // of the list wakes the thread again.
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
