//! The virtual ports of a program: what their senders send through, and what gives the app what
//! arrives at them.
//!
//! What a port sends goes through an [`OpenRoute`], as that of an output connection, so its notes
//! are kept and ended in the same way, and the thread of `Ports` offers the ends that wait. The
//! function of a port is called under the lock of [`Connections::virtual_ports`], as that of a
//! connection is under the lock of its table.

use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::time::Duration;

use tutti_midi_os::tutti_midi_time::Clock;
use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::virtual_endpoint::{Receiver, Sender};
use tutti_midi_os::{Error, VirtualEndpoint};
use tutti_rt_lock::Mutex;
use tutti_rt_panic::catch;
use web_time::Instant;

use super::note_end_retry::GIVE_UP_NOTE_ENDS_AFTER;
use super::outputs::{Destination, OpenRoute, OutputPort, call_without_functions};
use super::{Connections, in_function, is_in_function};
use crate::page_local::PageLocal;
use crate::virtual_port::VirtualPortEvent;

/// The function of a virtual port.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) type BoxedPortFunction = Box<dyn FnMut(VirtualPortEvent) + Send>;
/// The function of a virtual port. No page has one, as no browser publishes.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub(crate) type BoxedPortFunction = Box<dyn FnMut(VirtualPortEvent)>;

/// How much longer than the thread offers ends a close waits for it, to guard against a thread
/// that does not come to them.
const THREAD_DELAY_ALLOWANCE: Duration = Duration::from_millis(500);

/// What the senders of a virtual port, the port and the thread of `Ports` share.
pub(crate) struct VirtualRoute(Mutex<RouteState>);

struct RouteState {
    route: OpenRoute,
    /// Why the port has ended.
    error: Option<Error>,
    /// Set once the port is closed or dropped: nothing more is taken from its senders.
    is_closed: bool,
    /// Dropped by the thread once it has nothing more to offer, for the close that waits.
    on_ends_done: Option<SyncSender<()>>,
}

impl RouteState {
    fn takes_nothing(&self) -> bool {
        self.is_closed || self.error.is_some()
    }
}

/// What reads a virtual port and gives the app what it reads.
pub(crate) struct VirtualReader {
    route: Arc<VirtualRoute>,
    receiver: PageLocal<Receiver>,
    /// `None` once it is called no more.
    on_event: Option<PageLocal<BoxedPortFunction>>,
    /// The arrivals lost of which the function has been told.
    known_losses: Losses,
}

impl VirtualReader {
    /// Calls the function. If it panics, the port ends.
    fn deliver(&mut self, event: VirtualPortEvent) {
        if self.route.0.lock().is_closed {
            return;
        }
        let Some(on_event) = &mut self.on_event else {
            return;
        };
        if in_function(|| catch(|| on_event.with_mut(|on_event| on_event(event))).is_err()) {
            let on_event = self.on_event.take();
            // What it captured can panic again, and can drop connections and `Ports`.
            in_function(|| {
                let _ = catch(|| drop(on_event));
            });
        }
    }

    /// Gives the function what has arrived, and says when the port has ended. Returns whether
    /// ends of notes wait because it has ended it now.
    fn read(&mut self, clock: Clock) -> bool {
        // The port is read on the thread that published it.
        let Some(receiver) = self.receiver.with(Clone::clone) else {
            return false;
        };
        // What was lost by now came after what is in the queue.
        let losses = receiver.losses();
        while let Some(arrival) = receiver.next_event() {
            self.deliver(VirtualPortEvent::Received {
                at: clock.to_reading(arrival.arrived_at),
                packet: arrival.ump,
            });
        }
        let new_losses = losses.saturating_sub(self.known_losses);
        if new_losses != Losses::ZERO {
            self.known_losses = losses;
            self.deliver(VirtualPortEvent::PacketsLost { losses: new_losses });
        }
        // A function that has panicked, in this read or before.
        if self.on_event.is_none() {
            return self.route.end(Error::Panicked);
        }
        if receiver.is_closed()
            && let Some(error) = receiver.error()
            && self.route.error().is_none()
        {
            let are_ends_waiting = self.route.end(error.clone());
            self.deliver(VirtualPortEvent::Ended(error));
            return are_ends_waiting;
        }
        false
    }
}

impl VirtualRoute {
    /// Creates the route of a port that sends through `sender`.
    pub(crate) fn to(sender: Sender, protocol: Protocol, clock: Clock) -> Self {
        let destination = Destination::Virtual(sender);
        let port = OutputPort::new(destination, Some(protocol), clock);
        Self(Mutex::new(RouteState {
            route: OpenRoute::to(port),
            error: None,
            is_closed: false,
            on_ends_done: None,
        }))
    }

    /// Ends the port for `error`, if it has not ended: its notes are ended, and it takes nothing
    /// more. Returns whether some of the ends wait.
    fn end(&self, error: Error) -> bool {
        let mut state = self.0.lock();
        if state.takes_nothing() {
            return false;
        }
        let mut are_waiting = state.route.end_all_notes();
        // A port that the system has closed takes no end any more.
        if are_waiting && state.route.is_port_closed() {
            state.route.count_given_up();
            are_waiting = false;
        }
        state.error = Some(error);
        are_waiting
    }

    pub(crate) fn error(&self) -> Option<Error> {
        self.0.lock().error.clone()
    }

    pub(crate) fn send_at(
        &self,
        connections: &Connections,
        at: Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        let mut state = self.0.lock();
        if state.takes_nothing() {
            return Err(TrySendError::Disconnected(packets.to_vec()));
        }
        state.route.send_waiting_ends_first(connections, packets)?;
        let at = connections.clock().to_instant(at);
        state.route.send_packets(connections, at, packets)
    }

    pub(crate) fn give_up(&self, connections: &Connections, refused: &[Ump]) {
        let mut state = self.0.lock();
        if state.takes_nothing() {
            state.route.count_lost(refused.len());
            return;
        }
        state.route.give_up(connections, refused);
    }

    pub(crate) fn release(&self, connections: &Connections) {
        let mut state = self.0.lock();
        if !state.takes_nothing() {
            state.route.release(connections);
        }
    }

    pub(crate) fn losses(&self) -> Losses {
        self.0.lock().route.losses()
    }

    /// Closes the port of `endpoint`: ends its notes, waiting for the thread of `Ports` to offer
    /// what is refused, then waits for what is scheduled, and removes it. In a function of a
    /// connection it does not wait for the thread, which may be waiting for the function.
    pub(crate) fn close(
        &self,
        connections: &Connections,
        endpoint: VirtualEndpoint,
    ) -> Result<(), Error> {
        let (on_ends_done, ends_done) = mpsc::sync_channel::<()>(0);
        let mut state = self.0.lock();
        state.is_closed = true;
        let must_wait = state.route.end_all_notes() && !endpoint.is_closed() && !is_in_function();
        if must_wait {
            state.route.start_give_up_timer(Instant::now());
            state.on_ends_done = Some(on_ends_done);
        }
        drop(state);
        connections.wake();
        if must_wait {
            let timeout = GIVE_UP_NOTE_ENDS_AFTER + THREAD_DELAY_ALLOWANCE;
            // Nothing is sent: the wait is over when the thread drops the sender, or in time.
            let _ = ends_done.recv_timeout(timeout);
        }
        // The steps have nothing more to do with it.
        connections
            .virtual_routes
            .lock()
            .retain(|route| !std::ptr::eq(Arc::as_ptr(route), self));
        self.0.lock().route.count_given_up();
        let closed = call_without_functions(|| endpoint.close());
        self.0.lock().route.detach_port();
        closed
    }
}

impl Connections {
    pub(crate) fn add_virtual_port(
        &self,
        route: Arc<VirtualRoute>,
        receiver: Receiver,
        on_event: BoxedPortFunction,
    ) {
        self.virtual_routes.lock().push(Arc::clone(&route));
        self.virtual_ports.lock().push(VirtualReader {
            route,
            receiver: PageLocal::new(receiver),
            on_event: Some(PageLocal::new(on_event)),
            known_losses: Losses::ZERO,
        });
        self.wake();
    }

    /// Stops calling the function of the port of `route`. In a function of a connection the
    /// thread of `Ports` does it, as the lock may be taken around this call.
    pub(crate) fn remove_virtual_port(&self, route: &Arc<VirtualRoute>) {
        route.0.lock().is_closed = true;
        if is_in_function() {
            self.wake();
            return;
        }
        let mut ports = self.virtual_ports.lock();
        let index = ports
            .iter()
            .position(|port| Arc::ptr_eq(&port.route, route));
        let removed = index.map(|index| ports.remove(index));
        drop(ports);
        // What the app's function captured can run any code when it is dropped.
        drop(removed);
    }

    /// Gives the functions of the virtual ports what has arrived at them.
    pub(super) fn read_virtual_ports(&self, clock: Clock) {
        let mut ports = self.virtual_ports.lock();
        let mut are_ends_waiting = false;
        for port in ports.iter_mut() {
            are_ends_waiting |= port.read(clock);
        }
        let removed: Vec<_> = ports
            .extract_if(.., |port| port.route.0.lock().is_closed)
            .collect();
        drop(ports);
        for port in removed {
            in_function(|| {
                let _ = catch(|| drop(port));
            });
        }
        if are_ends_waiting {
            self.wake();
        }
    }

    /// Offers the ends that wait at the virtual ports, and returns when to do so again.
    pub(super) fn retry_virtual_note_ends(&self, now: Instant) -> Option<Instant> {
        let mut next_offer_at = None;
        for route in self.virtual_routes.lock().iter() {
            let mut state = route.0.lock();
            state.route.retry_note_ends(now);
            if state.is_closed && state.route.has_nothing_left_to_offer(now) {
                state.on_ends_done = None;
            } else {
                let due_at = state.route.next_note_end_retry();
                next_offer_at = next_offer_at.into_iter().chain(due_at).min();
            }
        }
        next_offer_at
    }
}
