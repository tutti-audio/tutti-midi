//! [`Core`]: what a client, its handles and its backend's threads share; and [`Owner`], which
//! owns the backend.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use crossbeam_queue::ArrayQueue;
use tutti_rt_gauge::Tally;
use tutti_rt_lock::Mutex;
use tutti_rt_panic::{Fuse, Fused};
use tutti_ump::tutti_units::Losses;

use crate::custom::{ClientInterface, InputInterface, Listing, OutputInterface, Settings};
use crate::notify::Notify;
use crate::one_shot::OneShot;
use crate::port_table::PortTable;
use crate::queue::push_or_lose;
use crate::status::Status;
use crate::{Backend, Error, Event, Port, PortDirection, PortId};
use tutti_midi_time::Clock;

/// A handle a backend opened, which the client lets go of when it closes.
#[derive(Debug)]
enum OpenedHandle {
    Input(Weak<dyn InputInterface>),
    Output(Weak<dyn OutputInterface>),
}

impl OpenedHandle {
    fn is_alive(&self) -> bool {
        match self {
            Self::Input(handle) => handle.strong_count() > 0,
            Self::Output(handle) => handle.strong_count() > 0,
        }
    }

    fn release(&self) {
        match self {
            Self::Input(handle) => {
                if let Some(handle) = handle.upgrade() {
                    handle.release();
                }
            }
            Self::Output(handle) => {
                if let Some(handle) = handle.upgrade() {
                    handle.release();
                }
            }
        }
    }
}

/// What a client, its handles and its backend share.
#[derive(Debug)]
pub(crate) struct Core {
    pub(crate) clock: Clock,
    pub(crate) settings: Settings,
    /// The application's hook, dropped when the client ends: a backend's thread that still holds a
    /// `Context` keeps nothing of the application's alive.
    notify: Mutex<Option<Notify>>,
    events: ArrayQueue<Event>,
    /// The events lost because the queue was full.
    events_lost: Tally<Losses>,
    table: Mutex<PortTable>,
    pub(crate) status: Status,
    /// The handles of the ports that handles are open on, and the state of each handle: a port
    /// that goes away ends them.
    open_handles: Mutex<Vec<(PortId, Weak<Status>)>>,
    /// The handles the client lets go of when it closes.
    releases: Mutex<Vec<OpenedHandle>>,
    /// Set when the client ends: the signal of every thread a backend started.
    stop: Arc<OneShot<()>>,
}

impl Core {
    pub(crate) fn new(clock: Clock, settings: Settings, notify: Option<Notify>) -> Self {
        let core = Self {
            clock,
            events: ArrayQueue::new(settings.event_capacity),
            events_lost: Tally::new(),
            settings,
            notify: Mutex::new(notify),
            table: Mutex::new(PortTable::default()),
            status: Status::default(),
            open_handles: Mutex::new(Vec::new()),
            releases: Mutex::new(Vec::new()),
            stop: Arc::new(OneShot::default()),
        };
        // The hook's lock is taken by every thread that delivers.
        crate::warm::lock_once(&core.notify);
        core
    }

    /// Notes that a handle with `status` is open on the port `handle`: when the port goes away,
    /// it ends with [`Error::NotFound`].
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if the port is not listed any more: it went away before the handle was
    /// noted, so no report of it would end the handle.
    pub(crate) fn opened_on(&self, handle: PortId, status: &Arc<Status>) -> Result<(), Error> {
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

    /// Calls the application's hook, if there still is one, with no lock of this crate held, and
    /// contains a panic of it. Returns whether the hook returned.
    pub(crate) fn call_hook(&self) -> bool {
        let hook = self.notify.lock().clone();
        hook.as_ref().is_none_or(Notify::call_contained)
    }

    /// Calls the hook; a panic of it ends the client with [`Error::Panicked`]. It does nothing once
    /// the client has ended.
    pub(crate) fn notify(&self) {
        if self.is_closed() {
            return;
        }
        if !self.call_hook() {
            self.status.fail(Error::Panicked);
            self.finish();
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.status.is_closed()
    }

    /// The signal of the threads a backend starts, set when the client ends.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(crate) fn stop(&self) -> Arc<OneShot<()>> {
        Arc::clone(&self.stop)
    }

    /// What follows the end of the client, however it ended: the threads of the backend are told,
    /// and the application's hook is dropped.
    fn finish(&self) {
        self.stop.set(());
        let hook = self.notify.lock().take();
        drop(hook);
    }

    /// Runs `body`, which belongs to a backend, and contains a panic of it: the client ends with
    /// [`Error::Panicked`] and `None` comes back.
    pub(crate) fn guarded<R>(&self, body: impl FnOnce() -> R) -> Option<R> {
        match Fuse::new().run(body) {
            Fused::Ran(value) => Some(value),
            Fused::Panicked | Fused::Skipped => {
                self.status.fail(Error::Panicked);
                self.finish();
                None
            }
        }
    }

    /// Runs the close of a backend's handle under the guard: a panic ends the client with
    /// [`Error::Panicked`] and is the close's error, and an error only the crate gives is named as
    /// the backend's mistake.
    pub(crate) fn guarded_close(
        &self,
        close: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        match self.guarded(close) {
            Some(result) => result.map_err(Error::into_backend_error),
            None => Err(Error::Panicked),
        }
    }

    /// Closes the client and has the handles that hold an operating system object let it go.
    /// Returns whether it was open.
    pub(crate) fn close(&self) -> bool {
        let was_open = self.status.close();
        self.release_handles();
        self.finish();
        was_open
    }

    /// Registers `handle`, which lets go of its operating system object when the client closes,
    /// and does so now if the client is closed already.
    fn release_on_close(&self, handle: OpenedHandle) {
        {
            let mut releases = self.releases.lock();
            releases.retain(OpenedHandle::is_alive);
            releases.push(handle);
        }
        // After registering: a close either follows the registration and releases the handle, or
        // came before it and the client is seen closed here.
        if self.is_closed() {
            self.release_handles();
        }
    }

    /// Has every registered handle let go.
    fn release_handles(&self) {
        let releases = std::mem::take(&mut *self.releases.lock());
        for release in releases {
            self.guarded(|| release.release());
        }
    }

    /// Ends the client on `error` (its first), and calls the hook if this ended it. A hook that
    /// panics ends nothing more. A client that has ended takes no second end, and a clean close is not rewritten as an error.
    pub(crate) fn fail(&self, error: Error) {
        if self.is_closed() {
            return;
        }
        if self.status.fail(error) {
            let _ = self.call_hook();
        }
        self.finish();
    }

    /// The body of every thread a backend starts through [`Context::spawn`](crate::custom::Context::spawn):
    /// a failure or a panic ends the client.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(crate) fn run_thread(&self, body: impl FnOnce() -> Result<(), Error>) {
        match Fuse::new().run(body) {
            Fused::Ran(Ok(())) => {}
            Fused::Ran(Err(error)) => self.fail(error),
            Fused::Panicked | Fused::Skipped => self.fail(Error::Panicked),
        }
    }

    /// Makes the listing `look` returns the list `ports` returns, and queues the events that say what
    /// changed, then `Ready` if this is the first complete listing. The look and the update are one
    /// step under the table's lock. Calls the hook if any event was queued, with no lock held. It
    /// does nothing once the client has ended.
    pub(crate) fn list_with(&self, look: impl FnOnce() -> Listing) {
        if self.is_closed() {
            return;
        }
        let queued = {
            let mut table = self.table.lock();
            let Listing { ports, replaced } = look();
            if self.is_closed() {
                return;
            }
            let mut events = table.update(ports, |handle| replaced.contains(&handle));
            events.extend(table.finish_listing());
            let queued = !events.is_empty();
            // The list is updated: a reader that sees an event sees the list that goes with it.
            for event in events {
                if let Event::Gone(handle) = &event {
                    self.end_open_handles(*handle);
                }
                push_or_lose(&self.events, &self.events_lost, event);
            }
            queued
        };
        if queued {
            self.notify();
        }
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
        self.events_lost.get()
    }

    /// Ends the handles that are open on the port `handle`, which is gone.
    fn end_open_handles(&self, handle: PortId) {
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
    pub(crate) fn port(&self, handle: PortId, direction: PortDirection) -> Result<Port, Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        self.table.lock().port(handle, direction)
    }
}

/// The owner of the backend: the last of a client and its handles to drop closes it.
#[derive(Debug)]
pub(crate) struct Owner {
    pub(crate) core: Arc<Core>,
    pub(crate) interface: Arc<dyn ClientInterface>,
    /// The built-in backend in use, `None` for a custom one.
    pub(crate) backend: Option<Backend>,
    interface_closed: AtomicBool,
}

impl Owner {
    pub(crate) fn new(
        core: Arc<Core>,
        interface: Arc<dyn ClientInterface>,
        backend: Option<Backend>,
    ) -> Self {
        Self {
            core,
            interface,
            backend,
            interface_closed: AtomicBool::new(false),
        }
    }

    /// Closes the client, then has the backend stop what delivers to it. The backend is told
    /// once, however often this is called. A backend that cannot stop makes it the client's
    /// error.
    pub(crate) fn end(&self) {
        self.core.close();
        if !self.interface_closed.swap(true, Ordering::AcqRel)
            && let Some(Err(error)) = self.core.guarded(|| self.interface.close())
        {
            self.core.status.fail(error.into_backend_error());
        }
    }

    /// Registers an opened input for release at close.
    pub(crate) fn release_input(&self, handle: &Arc<dyn InputInterface>) {
        self.core
            .release_on_close(OpenedHandle::Input(Arc::downgrade(handle)));
    }

    /// Registers an opened output for release at close.
    pub(crate) fn release_output(&self, handle: &Arc<dyn OutputInterface>) {
        self.core
            .release_on_close(OpenedHandle::Output(Arc::downgrade(handle)));
    }
}

impl Drop for Owner {
    /// Closes the client; the backend's threads are joined, each for at most `close_timeout`.
    fn drop(&mut self) {
        self.end();
    }
}
