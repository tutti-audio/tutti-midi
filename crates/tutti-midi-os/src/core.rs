//! [`Core`]: what a client, its handles and its thread share; and [`Owner`], which owns the thread.

use std::sync::{Arc, Weak};
use std::thread::JoinHandle;

use tutti_rt_lock::Mutex;
use tutti_rt_panic::Fuse;
use tutti_ump::tutti_units::Losses;

use crate::builder::Settings;
use crate::port_table::PortTable;
use crate::queue::Queue;
use crate::status::Status;
use crate::time::Clock;
use crate::{Error, Event, Port, PortDirection, PortHandle, backend};

#[cfg(any(services_backend, winmm_backend))]
/// What an open handle lets go of when its client closes: the operating system's object, so that
/// the port is free for other applications and nothing is delivered to a client that is closed.
///
/// `release` takes none of this crate's locks for a wait. A WinMM input's port is dropped in it,
/// and that drop waits for the driver's callbacks that are running to return (the binding's drop
/// joins the input's worker and looks at the callbacks once), so `Client::close` can wait for the
/// driver for that long.
pub(crate) trait Release: std::fmt::Debug + Send + Sync {
    /// Lets go of the operating system's object, without waiting for it. It does nothing the second
    /// time.
    fn release(&self);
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
    /// The handles the client lets go of when it closes.
    #[cfg(any(services_backend, winmm_backend))]
    releases: Mutex<Vec<Weak<dyn Release>>>,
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
            #[cfg(any(services_backend, winmm_backend))]
            releases: Mutex::new(Vec::new()),
        }
    }

    /// Notes that a handle with `status` is open on the port `handle`: when the port goes away,
    /// it ends with [`Error::NotFound`].
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if the port is not listed any more: it went away before the handle was
    /// noted, so no report of it would end the handle.
    pub(crate) fn opened_on(&self, handle: PortHandle, status: &Arc<Status>) -> Result<(), Error> {
        {
            let mut open = self.open_handles.lock();
            open.retain(|(_, status)| status.strong_count() > 0);
            open.push((handle, Arc::downgrade(status)));
        }
        // After noting the handle: a report that removes the port either follows the note, and
        // ends the handle, or came before it, and the list has lost the port.
        if self.table.lock().has(handle) {
            Ok(())
        } else {
            Err(Error::NotFound(handle))
        }
    }

    /// Calls the application's hook, if there is one. The caller holds no lock of this crate.
    pub(crate) fn notify(&self) {
        if let Some(notify) = &self.settings.notify {
            notify.call();
        }
    }

    /// Calls the hook from a thread of the operating system's, which this crate did not start and
    /// whose body it does not guard: a panic of the hook ends the client with [`Error::Panicked`].
    #[cfg(services_backend)]
    pub(crate) fn notify_contained(&self) {
        if let Some(notify) = &self.settings.notify
            && !notify.call_contained()
        {
            self.status.fail(Error::Panicked);
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.status.is_closed()
    }

    /// Closes the client, and has the backend see it: its thread is woken, or what delivers to
    /// it is stopped. The handles that hold an operating system object let it go. Returns whether
    /// it was open.
    ///
    /// A backend that cannot see the close (the wake of its thread failed) makes it the client's
    /// error: the thread then ends at its next turn, at most a [`watch_interval`] later.
    ///
    /// [`watch_interval`]: crate::Builder::watch_interval
    pub(crate) fn close(&self) -> bool {
        let was_open = self.status.close();
        if let Err(error) = self.platform.close() {
            self.status.fail(error);
        }
        #[cfg(any(services_backend, winmm_backend))]
        self.release_handles();
        was_open
    }

    /// Registers `handle`, which lets go of its operating system object when the client closes,
    /// and does so now if the client is closed already.
    #[cfg(any(services_backend, winmm_backend))]
    pub(crate) fn release_on_close(&self, handle: &Arc<dyn Release>) {
        {
            let mut releases = self.releases.lock();
            releases.retain(|release| release.strong_count() > 0);
            releases.push(Arc::downgrade(handle));
        }
        // After registering: a close either follows the registration and releases the handle, or
        // came before it and the client is seen closed here.
        if self.is_closed() {
            self.release_handles();
        }
    }

    /// Has every registered handle let go.
    #[cfg(any(services_backend, winmm_backend))]
    fn release_handles(&self) {
        let releases = std::mem::take(&mut *self.releases.lock());
        for release in releases {
            if let Some(release) = release.upgrade() {
                release.release();
            }
        }
    }

    /// Ends the client on `error` (its first), then calls the hook. A hook that panics ends
    /// nothing more.
    pub(crate) fn fail(&self, error: Error) {
        self.status.fail(error);
        let _ = Fuse::new().run(|| self.notify());
    }

    /// The body of every thread this crate starts: a failure or a panic ends the client.
    #[cfg(any(all(target_os = "linux", alsa_backend), winmm_backend))]
    pub(crate) fn run_thread(&self, body: impl FnOnce() -> Result<(), Error>) {
        match Fuse::new().run(body) {
            tutti_rt_panic::Fused::Ran(Ok(())) => {}
            tutti_rt_panic::Fused::Ran(Err(error)) => self.fail(error),
            tutti_rt_panic::Fused::Panicked | tutti_rt_panic::Fused::Skipped => {
                self.fail(Error::Panicked)
            }
        }
    }

    /// Makes `present` (the whole list of one look) the list `ports` returns, and queues the events that say
    /// what changed, then `Ready` if this is the first complete listing. Returns whether any event
    /// was queued; the caller then calls the hook, with no lock held.
    ///
    /// `replaced` names the handles whose port has a new owner though the look shows an
    /// identical one: they are reported `Gone` and `Present` again.
    pub(crate) fn list(&self, present: Vec<Port>, replaced: impl Fn(PortHandle) -> bool) -> bool {
        let mut table = self.table.lock();
        let mut events = table.update(present, replaced);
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
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the client is closed, and those of [`PortTable::port`].
    pub(crate) fn port(&self, handle: PortHandle, direction: PortDirection) -> Result<Port, Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        self.table.lock().port(handle, direction)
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
