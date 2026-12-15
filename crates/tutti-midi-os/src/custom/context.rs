//! [`Context`], [`Listing`], [`SpawnedThread`] and [`Stop`]: what a backend reaches the client's
//! shared state through.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use tutti_rt_lock::Mutex;
use tutti_ump::Instant;

use super::Settings;
use crate::core::Core;
use crate::one_shot::OneShot;
use crate::{Error, Port, PortId};

/// What a backend reaches the client's shared state through: the settings, the clock, the list of
/// ports, the hook and the client's error.
///
/// [`Builder::custom`](crate::Builder::custom) gives the function that makes the backend one. It is
/// cheap to clone, and `Send` and `Sync` (except on the web, see the [module](crate::custom)); a
/// backend keeps a clone for every thread that needs it. A backend that wraps another gives the
/// wrapped one the same `Context` (or a clone of it), so both deliver into the one client.
///
/// # What a `Context` keeps alive
///
/// A `Context` keeps the client's shared state alive, not the client open: the settings, the
/// queues of events and the list of ports, until the last `Context` and sink is dropped. It does
/// not keep the application's hook alive past the close: when the client closes or ends on an error,
/// the hook is dropped, so a thread of the backend that still holds a `Context` pins nothing the
/// application gave.
///
/// Once the client is closed, [`is_closed`](Self::is_closed) is `true`, and [`list`](Self::list),
/// [`list_with`](Self::list_with), [`notify`](Self::notify) and [`fail`](Self::fail) do nothing
/// (the `fail` that ends the client calls the hook once, before it is dropped).
#[derive(Clone, Debug)]
pub struct Context {
    core: Arc<Core>,
}

impl Context {
    pub(crate) fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    /// The settings the client was opened with.
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.core.settings
    }

    /// The client's current time: an instant of its clock, which every
    /// [`Arrival`](crate::Arrival) and every `send_at` is on.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.core.clock.now()
    }

    /// Makes `listing` the client's list of ports, queues the [`Event`](crate::Event)s that say
    /// what changed, and the first time, [`Event::Ready`](crate::Event::Ready). Calls the hook
    /// if it queued an event.
    ///
    /// Calls are applied in the order they take the crate's lock, which is not the order the
    /// backend looked at its system in when two threads look. A backend that lists from more than
    /// one thread uses [`list_with`](Self::list_with). Call it with no lock of the backend's held:
    /// the hook is the application's code, and may call the client.
    pub fn list(&self, listing: Listing) {
        self.core.list_with(|| listing);
    }

    /// Looks at the system with `look`, and makes what it returns the client's list, as
    /// [`list`](Self::list) does, with the look and the update one step: no other listing is applied
    /// between them, so a listing never replaces a newer look with an older one, however many
    /// threads list.
    ///
    /// `look` runs with the crate's lock of the list held, so it must be quick, must not call the
    /// client, and must not call anything that waits for another thread's listing. The hook is
    /// called after the lock is let go.
    pub fn list_with(&self, look: impl FnOnce() -> Listing) {
        self.core.list_with(look);
    }

    /// Ends the client on `error`: [`Client::error`](crate::Client::error) reports the first one,
    /// every handle reads closed, and the hook is called once. Call it for a failure of the whole
    /// system (the service stopped, access was denied), not for one handle's, with no lock of the
    /// backend's held.
    pub fn fail(&self, error: Error) {
        self.core.fail(error);
    }

    /// Calls the application's hook ([`Builder::notify`](crate::Builder::notify)), if there is
    /// one: something may be waiting to be read. It never blocks and is safe from any thread. A
    /// hook that panics ends the client with [`Error::Panicked`] (see the table of panics in the
    /// [module](crate::custom)). It does nothing once the client is closed.
    ///
    /// Call it with no lock of the backend's held.
    pub fn notify(&self) {
        self.core.notify();
    }

    /// Whether the client is closed: it was closed, or ended on an error.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.core.is_closed()
    }

    /// Starts a thread named `name` that runs `body`, and contains it: an error `body` returns, and
    /// a panic, end the client ([`fail`](Self::fail)).
    ///
    /// The body is given a [`Stop`], which the crate sets when the client closes, so a thread that
    /// waits on it ends with the client. The [`SpawnedThread`] joins the thread, bounded by
    /// [`Settings::close_timeout`], when [`join`](SpawnedThread::join) is called or it drops, so a
    /// close never hangs on a thread that does not end.
    ///
    /// Start a thread only where the system needs something waiting (a descriptor to poll, a
    /// run loop, a timer), and wake it from
    /// [`ClientInterface::close`](crate::custom::ClientInterface::close).
    ///
    /// # Errors
    ///
    /// [`Error::Thread`] if the operating system refuses the thread, and [`Error::Unsupported`] on
    /// `wasm32-unknown-unknown`, which has none.
    pub fn spawn(
        &self,
        name: &str,
        body: impl FnOnce(Stop) -> Result<(), Error> + Send + 'static,
    ) -> Result<SpawnedThread, Error> {
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        {
            let _ = (name, body);
            Err(Error::Unsupported("the web has no threads"))
        }
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        self.spawn_native(name, body)
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    fn spawn_native(
        &self,
        name: &str,
        body: impl FnOnce(Stop) -> Result<(), Error> + Send + 'static,
    ) -> Result<SpawnedThread, Error> {
        let run = Arc::clone(&self.core);
        let stop = Stop(self.core.stop());
        let ended = Arc::new(OneShot::default());
        let signal = Arc::clone(&ended);
        let handle = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                run.run_thread(|| body(stop));
                signal.set(());
            })
            .map_err(|error| Error::Thread(Arc::new(error)))?;
        Ok(SpawnedThread {
            handle: Mutex::new(Some(handle)),
            ended,
            bound: self.core.settings.close_timeout,
        })
    }
}

/// The whole list of ports one look at the system found, and the ports whose owner changed.
///
/// [`Context::list`] takes it. The client compares it with the list it keeps: a port that is new,
/// or changed in its name, direction, protocol or endpoint, is reported
/// [`Present`](crate::Event::Present); one that is no longer in the list, is reported
/// [`Gone`](crate::Event::Gone), and ends the handles open on it with [`Error::NotFound`].
///
/// `Listing` is `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::custom::Listing;
/// use tutti_midi_os::PortId;
///
/// let listing = Listing::new(Vec::new()).with_replaced([PortId::from(3)]);
/// assert!(listing.ports().is_empty());
/// assert_eq!(listing.replaced().collect::<Vec<_>>(), [PortId::from(3)]);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Listing {
    pub(crate) ports: Vec<Port>,
    pub(crate) replaced: BTreeSet<PortId>,
}

impl Listing {
    /// A listing of `ports`, with no port replaced.
    #[must_use]
    pub fn new(ports: Vec<Port>) -> Self {
        Self {
            ports,
            replaced: BTreeSet::new(),
        }
    }

    /// This listing with `handles` named as the ports whose owner changed though the listing shows
    /// an identical one (ALSA reuses a client number): each is reported `Gone` and then
    /// `Present`, so a handle never silently names another device.
    #[must_use]
    pub fn with_replaced(mut self, handles: impl IntoIterator<Item = PortId>) -> Self {
        self.replaced.extend(handles);
        self
    }

    /// Every port present. A port that is not here is gone.
    #[must_use]
    pub fn ports(&self) -> &[Port] {
        &self.ports
    }

    /// The handles whose port has a new owner.
    pub fn replaced(&self) -> impl Iterator<Item = PortId> + '_ {
        self.replaced.iter().copied()
    }
}

/// A signal the crate sets when the client closes or ends on an error, given to the body of every
/// thread [`Context::spawn`] starts.
///
/// A thread that sleeps or waits with a bound waits on it ([`wait`](Self::wait)); a thread that
/// polls a descriptor still needs the backend to wake it, but a thread that forgot to be woken
/// does not hang the close: the join is bounded.
///
/// `Stop` is `Send` and `Sync`.
#[derive(Clone, Debug)]
pub struct Stop(Arc<OneShot<()>>);

impl Stop {
    /// Whether the client has closed.
    #[must_use]
    pub fn is_set(&self) -> bool {
        self.0.wait(Duration::ZERO).is_some()
    }

    /// Waits until the client closes, for at most `timeout`. Returns whether it did.
    #[must_use]
    pub fn wait(&self, timeout: Duration) -> bool {
        self.0.wait(timeout).is_some()
    }
}

/// A thread a backend started with [`Context::spawn`], joined when it drops.
///
/// `SpawnedThread` is `Send` and `Sync`.
#[derive(Debug)]
pub struct SpawnedThread {
    handle: Mutex<Option<JoinHandle<()>>>,
    ended: Arc<OneShot<()>>,
    bound: Duration,
}

impl SpawnedThread {
    /// Waits for the thread to end, for at most [`Settings::close_timeout`]. It does nothing the
    /// second time, and does nothing when called from the thread itself (a hook that closes the
    /// client runs on the backend's thread), so a thread never waits for itself.
    ///
    /// The thread ends when the client is closed and the backend has woken it, or when it waits
    /// on its [`Stop`].
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if the thread has not ended at the bound. It is left to end on its own,
    /// and a later `join` finds nothing to wait for.
    pub fn join(&self) -> Result<(), Error> {
        let handle = self.handle.lock().take();
        let Some(handle) = handle else {
            return Ok(());
        };
        if handle.thread().id() == std::thread::current().id() {
            return Ok(());
        }
        if self.ended.wait(self.bound).is_some() {
            // A panic of the body was contained and recorded as the client's error.
            let _ = handle.join();
            Ok(())
        } else {
            Err(Error::timed_out("a thread of the backend to end"))
        }
    }
}

impl Drop for SpawnedThread {
    /// Joins the thread, for at most the close timeout: a backend wakes it first.
    fn drop(&mut self) {
        let _ = self.join();
    }
}
