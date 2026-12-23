//! [`Context`]: what a backend reaches the client's shared state through.

use std::sync::Arc;

use tutti_ump::Instant;

use super::{Listing, Settings, SpawnedThread, Stop};
use crate::Error;
use crate::core::Core;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use crate::one_shot::OneShot;

/// What a backend reaches the client's shared state through: the settings, the clock, the list of
/// ports, the function set with [`Builder::notify`](crate::Builder::notify) and the client's error.
///
/// [`Builder::custom`](crate::Builder::custom) gives the function that makes the backend one. It is
/// cheap to clone, and `Send` and `Sync` (except on the web, see the [module](crate::custom)); a
/// backend keeps a clone for every thread that needs it. A backend that wraps another gives the
/// wrapped one the same `Context` (or a clone of it), so both deliver into the one client.
///
/// # What a `Context` keeps alive
///
/// A `Context` keeps the client's shared state alive, though not the client open: the settings,
/// the queues of events and the list of ports stay until the last `Context` and sink is dropped.
/// It does not keep the application's function alive past the close: when the client closes or
/// ends with an error that function is dropped, so a thread of the backend that still holds a
/// `Context` does not keep anything the application gave it.
///
/// Once the client is closed, [`is_closed`](Self::is_closed) is `true`, and [`list`](Self::list),
/// [`list_with`](Self::list_with), [`notify`](Self::notify) and [`fail`](Self::fail) do nothing
/// (the `fail` that ends the client calls the function once, before it is dropped).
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
    /// what changed, and the first time, [`Event::Ready`](crate::Event::Ready). Calls the function
    /// set with [`Builder::notify`](crate::Builder::notify) if it queued an event.
    ///
    /// Calls are applied in the order they take the crate's lock, which is not the order the
    /// backend looked at its system in when two threads look. A backend that lists from more than
    /// one thread uses [`list_with`](Self::list_with). Call it while holding none of the backend's
    /// locks: the function is the application's code, and may call the client.
    pub fn list(&self, listing: Listing) {
        self.core.list_with(|| listing);
    }

    /// Lists the system with `list_ports`, and makes what it returns the client's list, as
    /// [`list`](Self::list) does, with the look and the update as one step: no other listing is
    /// applied between them, so a listing never replaces a newer look with an older one, however
    /// many threads list.
    ///
    /// # Deadlocks
    ///
    /// `list_ports` runs while this crate holds the lock on the list of ports, so it must be quick. If it
    /// calls [`Client::ports`](crate::Client::ports) or [`list`](Self::list), which take that lock,
    /// or waits for another thread's listing, the call never returns. The function set with
    /// [`Builder::notify`](crate::Builder::notify) is called after the lock is released.
    pub fn list_with(&self, list_ports: impl FnOnce() -> Listing) {
        self.core.list_with(list_ports);
    }

    /// Ends the client with `error`: [`Client::error`](crate::Client::error) returns the first one,
    /// every input and output is closed, and the function set with
    /// [`Builder::notify`](crate::Builder::notify) is called once. Call it for a failure of the
    /// whole system (the service stopped, access was denied), not for one input's or output's, while
    /// holding none of the backend's locks.
    pub fn fail(&self, error: Error) {
        self.core.fail(error);
    }

    /// Calls the function set with [`Builder::notify`](crate::Builder::notify), if there is one:
    /// something may be waiting to be read. The call is safe from any thread and does not block. If
    /// the function panics the client ends with [`Error::Panicked`] (see the table of panics in the
    /// [module](crate::custom)). It does nothing once the client is closed.
    ///
    /// Call it while holding none of the backend's locks.
    pub fn notify(&self) {
        self.core.notify();
    }

    /// Whether the client is closed: it was closed, or ended on an error.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.core.is_closed()
    }

    /// Starts a thread named `name` that runs `body`. An error `body` returns, and a panic that is
    /// caught, end the client ([`fail`](Self::fail)).
    ///
    /// The body is given a [`Stop`], which the crate sets when the client closes, so a thread that
    /// waits on it ends with the client. The [`SpawnedThread`] joins the thread, giving up after
    /// [`Settings::close_timeout`], when [`join`](SpawnedThread::join) is called or it is dropped,
    /// so a close never hangs on a thread that does not end.
    ///
    /// Start a thread only where the system needs something waiting (a descriptor to poll, a
    /// run loop, a timer), and wake it from
    /// [`ClientInterface::close`](crate::custom::ClientInterface::close).
    ///
    /// # Errors
    ///
    /// [`Error::Thread`] if the operating system refuses the thread, and [`Error::Unsupported`] on
    /// `wasm32-unknown-unknown`, which has no threads.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use tutti_midi_os::custom::{
    ///     ClientInterface, InputHandle, OpenInput, OpenOutput, OutputHandle, SpawnedThread,
    /// };
    /// use tutti_midi_os::{Builder, Error};
    ///
    /// /// A backend with a thread that waits until the client closes.
    /// #[derive(Debug)]
    /// struct Waiting {
    ///     thread: SpawnedThread,
    /// }
    ///
    /// impl ClientInterface for Waiting {
    ///     fn open_input(&self, _: OpenInput<'_>) -> Result<InputHandle, Error> {
    ///         Err(Error::Unsupported("no input"))
    ///     }
    ///
    ///     fn open_output(&self, _: OpenOutput<'_>) -> Result<OutputHandle, Error> {
    ///         Err(Error::Unsupported("no output"))
    ///     }
    ///
    ///     fn close(&self) -> Result<(), Error> {
    ///         // The client has set the thread's `Stop`, so the thread ends; this waits for it.
    ///         self.thread.join()
    ///     }
    /// }
    ///
    /// # fn main() -> Result<(), Error> {
    /// let client = Builder::new()
    ///     .custom(|context| {
    ///         let thread = context.spawn("waiting", |stop| {
    ///             while !stop.wait_timeout(Duration::from_millis(50)) {}
    ///             Ok(())
    ///         })?;
    ///         Ok(Waiting { thread })
    ///     })
    ///     .open()?;
    /// client.close();
    /// # Ok(())
    /// # }
    /// ```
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
        let stop = Stop::new(self.core.stop());
        let ended = Arc::new(OneShot::default());
        let signal = Arc::clone(&ended);
        let handle = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                run.run_thread(|| body(stop));
                signal.set(());
            })
            .map_err(|error| Error::Thread(Arc::new(error)))?;
        Ok(SpawnedThread::new(
            handle,
            ended,
            self.core.settings.close_timeout,
        ))
    }
}
