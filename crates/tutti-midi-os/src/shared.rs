//! What a client, its handles and its thread share: whether each is closed, the list of ports and
//! the queue of events, and the owner of the thread.

use std::sync::{Arc, Weak};
use std::thread::JoinHandle;

use tutti_rt_lock::Mutex;
use tutti_rt_panic::{Fuse, Fused};
use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;

use crate::builder::Settings;
use crate::ports::PortTable;
use crate::queue::Queue;
use crate::time::Clock;
use crate::{Arrival, Error, Event, Port, PortDirection, PortHandle, backend};

/// Whether a client or a handle is closed, and why it ended if it ended on an error.
#[derive(Debug, Default)]
pub(crate) struct Status(Mutex<Ended>);

#[derive(Debug, Default)]
struct Ended {
    closed: bool,
    error: Option<Error>,
}

impl Status {
    pub(crate) fn is_closed(&self) -> bool {
        self.0.lock().closed
    }

    /// The first error that ended it.
    pub(crate) fn error(&self) -> Option<Error> {
        self.0.lock().error.clone()
    }

    /// Closes it. Returns whether it was open.
    pub(crate) fn close(&self) -> bool {
        !std::mem::replace(&mut self.0.lock().closed, true)
    }

    /// Ends it on `error`, which is kept if it is the first. Returns whether it was open.
    pub(crate) fn fail(&self, error: Error) -> bool {
        let mut ended = self.0.lock();
        ended.error.get_or_insert(error);
        !std::mem::replace(&mut ended.closed, true)
    }
}

/// What a client's handles and its thread share.
#[derive(Debug)]
pub(crate) struct Core {
    pub(crate) clock: Clock,
    pub(crate) settings: Settings,
    events: Queue<Event>,
    table: Mutex<PortTable>,
    pub(crate) status: Status,
    pub(crate) platform: backend::Platform,
    /// The handles of the ports that handles are open on, and the state of each handle: a port
    /// that goes away ends them.
    open_handles: Mutex<Vec<(PortHandle, Weak<Status>)>>,
}

impl Core {
    pub(crate) fn new(clock: Clock, settings: Settings, platform: backend::Platform) -> Self {
        Self {
            clock,
            events: Queue::new(settings.event_capacity),
            settings,
            table: Mutex::new(PortTable::new()),
            status: Status::default(),
            platform,
            open_handles: Mutex::new(Vec::new()),
        }
    }

    /// Notes that a handle with `status` is open on the port `handle`: when the port goes away,
    /// it ends with [`Error::NotFound`].
    pub(crate) fn opened_on(&self, handle: PortHandle, status: &Arc<Status>) {
        let mut open = self.open_handles.lock();
        open.retain(|(_, status)| status.strong_count() > 0);
        open.push((handle, Arc::downgrade(status)));
    }

    /// Calls the application's hook, if there is one. The caller holds no lock of this crate.
    pub(crate) fn notify(&self) {
        if let Some(notify) = &self.settings.notify {
            notify.call();
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.status.is_closed()
    }

    /// Closes the client and wakes its thread. Returns whether it was open.
    pub(crate) fn close(&self) -> bool {
        let was_open = self.status.close();
        self.platform.wake();
        was_open
    }

    /// Ends the client on `error` (its first), then calls the hook. A hook that panics ends
    /// nothing more.
    pub(crate) fn fail(&self, error: Error) {
        self.status.fail(error);
        let _ = Fuse::new().run(|| self.notify());
    }

    /// The body of every thread this crate starts: a failure or a panic ends the client.
    pub(crate) fn run_thread(&self, body: impl FnOnce() -> Result<(), Error>) {
        match Fuse::new().run(body) {
            Fused::Ran(Ok(())) => {}
            Fused::Ran(Err(error)) => self.fail(error),
            Fused::Panicked | Fused::Skipped => self.fail(Error::Panicked),
        }
    }

    /// Makes `present` (the whole list of one look) the list `ports` returns, and queues the events that say
    /// what changed, then `Ready` if this is the first complete listing. Returns whether any event
    /// was queued; the caller then calls the hook, with no lock held.
    ///
    /// `departed` names the handles whose port has a new occupant though the look shows an
    /// identical one: they are reported `Gone` and `Present` again.
    pub(crate) fn list(&self, present: Vec<Port>, departed: impl Fn(PortHandle) -> bool) -> bool {
        let mut table = self.table.lock();
        let mut events = table.update(present, departed);
        events.extend(table.finish_listing());
        let queued = !events.is_empty();
        // The list is updated: a reader that sees an event sees the list that goes with it.
        for event in events {
            if let Event::Gone(handle) = &event {
                self.end_open_handles(*handle);
            }
            self.events.push(event);
        }
        queued
    }

    /// The list of ports as the events have reported it.
    pub(crate) fn ports(&self) -> Vec<Port> {
        self.table.lock().ports()
    }

    /// The oldest event not yet read.
    pub(crate) fn next_event(&self) -> Option<Event> {
        self.events.pop()
    }

    /// The events lost because the queue was full.
    pub(crate) fn event_losses(&self) -> Losses {
        self.events.losses()
    }

    /// Ends the handles that are open on the port `handle`, which is gone.
    fn end_open_handles(&self, handle: PortHandle) {
        let mut open = self.open_handles.lock();
        open.retain(|(_, status)| status.strong_count() > 0);
        for (_, status) in open.iter().filter(|(port, _)| *port == handle) {
            if let Some(status) = status.upgrade() {
                status.fail(Error::NotFound(handle));
            }
        }
        open.retain(|(port, _)| *port != handle);
    }

    /// The listed port `handle` that allows `direction`.
    pub(crate) fn port(&self, handle: PortHandle, direction: PortDirection) -> Result<Port, Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        let table = self.table.lock();
        if !table.is_ready() {
            return Err(Error::NotReady);
        }
        let port = table.get(handle).ok_or(Error::NotFound(handle))?;
        let allowed = match direction {
            PortDirection::Input => port.direction.is_input(),
            _ => port.direction.is_output(),
        };
        if allowed {
            Ok(port)
        } else {
            Err(Error::WrongDirection {
                handle,
                needed: direction,
            })
        }
    }
}

/// The owner of the thread: the last of a client and its handles to drop stops it and joins it.
#[derive(Debug)]
pub(crate) struct Owner {
    pub(crate) core: Arc<Core>,
    pub(crate) thread: Mutex<Option<JoinHandle<()>>>,
}

impl Owner {
    /// Closes the client, then stops its thread and joins it. It does nothing the second time,
    /// and does not join the thread it is called on.
    pub(crate) fn end(&self) {
        self.core.close();
        let thread = self.thread.lock().take();
        if let Some(thread) = thread
            && thread.thread().id() != std::thread::current().id()
        {
            // A panic of the thread was contained and recorded as the client's error.
            let _ = thread.join();
        }
    }
}

impl Drop for Owner {
    /// Stops the thread and joins it, without waiting on the operating system.
    fn drop(&mut self) {
        self.end();
    }
}

/// What an input and its thread share: the arrivals, and whether it is closed.
#[derive(Debug)]
pub(crate) struct InputState {
    pub(crate) port: PortHandle,
    pub(crate) protocol: Protocol,
    pub(crate) arrivals: Queue<Arrival>,
    pub(crate) status: Arc<Status>,
}

impl InputState {
    /// The state of an input of `port`, in `protocol`; `status` is shared with the output half
    /// of a [`VirtualEndpoint`](crate::VirtualEndpoint).
    pub(crate) fn new(
        port: PortHandle,
        protocol: Protocol,
        capacity: usize,
        status: Arc<Status>,
    ) -> Self {
        Self {
            port,
            protocol,
            arrivals: Queue::new(capacity),
            status,
        }
    }
}

/// What an output and the thread that serves it share: the packets taken and not sent, and
/// whether it is closed.
#[derive(Debug)]
pub(crate) struct OutputState {
    pub(crate) port: PortHandle,
    pub(crate) protocol: Protocol,
    unsent: Mutex<Losses>,
    pub(crate) status: Arc<Status>,
}

impl OutputState {
    /// The state of an output to `port`, in `protocol`; `status` is shared with the input half
    /// of a [`VirtualEndpoint`](crate::VirtualEndpoint).
    pub(crate) fn new(port: PortHandle, protocol: Protocol, status: Arc<Status>) -> Self {
        Self {
            port,
            protocol,
            unsent: Mutex::new(Losses::ZERO),
            status,
        }
    }

    /// The packets taken and then not sent.
    pub(crate) fn unsent(&self) -> Losses {
        *self.unsent.lock()
    }

    /// Counts packets taken and then not sent.
    pub(crate) fn lose(&self, losses: Losses) {
        *self.unsent.lock() += losses;
    }
}

#[cfg(test)]
mod tests;
