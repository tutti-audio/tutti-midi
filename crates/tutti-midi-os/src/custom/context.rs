//! [`Context`]: what a backend reaches the client's shared state through.

use std::sync::Arc;

use tutti_ump::Instant;

use super::{Listing, Settings, SpawnedThread, Stop};
use crate::Error;
use crate::core::Core;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use crate::one_shot::OneShot;

/// A backend's way into the client: its settings, clock, port list, notify function and error.
///
/// [`Builder::custom`](crate::Builder::custom) hands one to your function. It is cheap to clone, so
/// keep one for each thread that needs it.
///
/// # What it keeps alive
///
/// A `Context` keeps the client's settings, queues and port list in memory, but does not keep the
/// client open. Nor does it keep the notify function: that is dropped when the client closes or
/// ends.
///
/// After the close, [`is_closed`](Self::is_closed) is `true`, and [`list`](Self::list),
/// [`list_with`](Self::list_with), [`notify`](Self::notify) and [`fail`](Self::fail) do nothing.
/// The `fail` that ends the client calls the notify function once, before dropping it.
///
/// # Examples
///
/// See the [module's example](crate::custom#examples).
///
/// # Platform-specific behavior
///
/// `Context` is `Send` and `Sync`, except on `wasm32-unknown-unknown`, where it need not be.
#[derive(Clone, Debug)]
pub struct Context {
    core: Arc<Core>,
}

impl Context {
    pub(crate) fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    /// Returns the settings the client was opened with.
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.core.settings
    }

    /// Returns the client's current time, for stamping what arrives.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.core.clock.now()
    }

    /// Replaces the client's port list with `listing`.
    ///
    /// The crate queues an [`Event`](crate::Event) for each change, and
    /// [`Event::Ready`](crate::Event::Ready) the first time. It calls the notify function if
    /// anything was queued.
    ///
    /// Two threads that call this are applied in the order they take the crate's lock, not the
    /// order they looked at their system, so use [`list_with`](Self::list_with) then. Hold none of
    /// your own locks while calling it.
    ///
    /// # Examples
    ///
    /// The [module's example](crate::custom#examples) calls it once.
    pub fn list(&self, listing: Listing) {
        self.core.list_with(|| listing);
    }

    /// Calls `list_ports` and replaces the port list with what it returns, as one step.
    ///
    /// Use it where several threads list: a newer look is never replaced by an older one.
    ///
    /// # Deadlocks
    ///
    /// `list_ports` runs while the crate has the port list locked, so it must be quick. It must not
    /// call [`Client::ports`](crate::Client::ports) or [`list`](Self::list), which take that lock,
    /// or wait for another thread's listing: the call would never return. The notify function is
    /// called after the lock is released.
    ///
    /// # Examples
    ///
    /// ```
    /// # use tutti_midi_os::custom::{Context, Listing};
    /// # use tutti_midi_os::Port;
    /// /// Call this when your system says its devices changed.
    /// fn rescan(context: &Context, scan: impl FnOnce() -> Vec<Port>) {
    ///     context.list_with(|| Listing::new(scan()));
    /// }
    /// ```
    pub fn list_with(&self, list_ports: impl FnOnce() -> Listing) {
        self.core.list_with(list_ports);
    }

    /// Ends the client with `error`, for a failure of the whole system.
    ///
    /// [`Client::error`](crate::Client::error) returns the first such error, every input and output
    /// is closed, and the notify function is called once. For one input or output, use its sink.
    /// Hold none of your own locks while calling it.
    ///
    /// # Examples
    ///
    /// ```
    /// # use tutti_midi_os::custom::Context;
    /// use tutti_midi_os::{Error, Unavailable};
    ///
    /// fn service_stopped(context: &Context) {
    ///     context.fail(Error::Unavailable(Unavailable::ServiceNotRunning));
    /// }
    /// ```
    pub fn fail(&self, error: Error) {
        self.core.fail(error);
    }

    /// Calls the notify function, if there is one: something may be waiting to be read.
    ///
    /// It is safe from any thread and does not block. If the function panics, the client ends with
    /// [`Error::Panicked`] (see the [table](crate::custom#a-panic-in-the-notify-function)). It does
    /// nothing after the close. Hold none of your own locks while calling it.
    pub fn notify(&self) {
        self.core.notify();
    }

    /// Returns `true` if the client was closed or ended with an error.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.core.is_closed()
    }

    /// Returns the first error that ended the client.
    #[cfg(target_os = "macos")]
    pub(crate) fn error(&self) -> Option<Error> {
        self.core.status.error()
    }

    /// Starts a thread named `name` that runs `body`.
    ///
    /// Start one only where your system needs something waiting: a descriptor to poll, a run loop,
    /// a timer. An error that `body` returns, or a panic in it, ends the client.
    ///
    /// `body` gets a [`Stop`], set when the client closes, so a thread that waits on it ends with
    /// the client. Wake a thread that is blocked elsewhere from
    /// [`ClientInterface::close`](crate::custom::ClientInterface::close). The [`SpawnedThread`]
    /// joins the thread when [`join`](SpawnedThread::join) is called or it is dropped, and gives up
    /// after [`Settings::close_timeout`], so a close never hangs.
    ///
    /// # Errors
    ///
    /// [`Error::Thread`] if the system refuses the thread, and [`Error::Unsupported`] on
    /// `wasm32-unknown-unknown`, which has no threads.
    ///
    /// # Examples
    ///
    /// A backend with a thread that waits until the client closes:
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use tutti_midi_os::custom::{
    ///     ClientInterface, InputHandle, OpenInput, OpenOutput, OutputHandle, SpawnedThread,
    /// };
    /// use tutti_midi_os::{Builder, Error};
    ///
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
