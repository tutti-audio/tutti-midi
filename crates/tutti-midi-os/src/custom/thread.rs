//! [`SpawnedThread`] and [`Stop`]: a thread a backend starts and the signal that ends it.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use tutti_rt_lock::Mutex;

use crate::Error;
use crate::one_shot::OneShot;

/// A flag that becomes set when the client closes or ends with an error.
///
/// [`Context::spawn`](crate::custom::Context::spawn) passes one to the body of every thread it
/// starts. A thread that sleeps waits with [`wait_timeout`](Self::wait_timeout), which returns as
/// soon as the flag is set. A thread blocked elsewhere (polling a descriptor, say) must be woken by
/// [`ClientInterface::close`](crate::custom::ClientInterface::close). A thread that ignores the flag
/// cannot hang the close: [`SpawnedThread::join`] gives up after
/// [`Settings::close_timeout`](crate::custom::Settings::close_timeout).
///
/// `Stop` is `Send` and `Sync`.
#[derive(Clone, Debug)]
pub struct Stop(Arc<OneShot<()>>);

impl Stop {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(super) fn new(signal: Arc<OneShot<()>>) -> Self {
        Self(signal)
    }

    /// Waits until the flag is set, for at most `timeout`, and returns whether it is set. With
    /// `Duration::ZERO` it only looks.
    #[must_use]
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        self.0.wait(timeout).is_some()
    }
}

/// A thread a backend started with [`Context::spawn`](crate::custom::Context::spawn). It is joined
/// when this value is dropped, or earlier by [`join`](Self::join).
///
/// `SpawnedThread` is `Send` and `Sync`.
#[derive(Debug)]
pub struct SpawnedThread {
    handle: Mutex<Option<JoinHandle<()>>>,
    ended: Arc<OneShot<()>>,
    bound: Duration,
}

impl SpawnedThread {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(super) fn new(handle: JoinHandle<()>, ended: Arc<OneShot<()>>, bound: Duration) -> Self {
        Self {
            handle: Mutex::new(Some(handle)),
            ended,
            bound,
        }
    }

    /// Waits for the thread to end, for at most [`Settings::close_timeout`](crate::custom::Settings::close_timeout). It does nothing the
    /// second time, and does nothing when called from the thread itself (a function set with `Builder::notify` that closes the
    /// client runs on the backend's thread), so a thread never waits for itself; a later call
    /// from another thread still waits.
    ///
    /// The thread ends when the client is closed and the backend has woken it, or when it waits
    /// on its [`Stop`].
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if the thread has not ended at the bound. It is left to end on its own,
    /// and a later `join` finds nothing to wait for.
    pub fn join(&self) -> Result<(), Error> {
        let handle = {
            let mut slot = self.handle.lock();
            // From the thread itself nothing is taken, so a join from another thread still waits.
            if slot
                .as_ref()
                .is_some_and(|handle| handle.thread().id() == std::thread::current().id())
            {
                return Ok(());
            }
            slot.take()
        };
        let Some(handle) = handle else {
            return Ok(());
        };
        if self.ended.wait(self.bound).is_some() {
            // A panic of the body was caught and recorded as the client's error.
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
