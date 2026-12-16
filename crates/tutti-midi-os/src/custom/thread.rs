//! [`SpawnedThread`] and [`Stop`]: a thread a backend starts and the signal that ends it.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use tutti_rt_lock::Mutex;

use crate::Error;
use crate::one_shot::OneShot;

/// A signal the crate sets when the client closes or ends on an error, given to the body of every
/// thread [`Context::spawn`](crate::custom::Context::spawn) starts.
///
/// A thread that sleeps or waits with a bound waits on it ([`wait_timeout`](Self::wait_timeout)); a thread that
/// polls a descriptor still needs the backend to wake it, but a thread that forgot to be woken
/// does not hang the close: the join is bounded.
///
/// `Stop` is `Send` and `Sync`.
#[derive(Clone, Debug)]
pub struct Stop(Arc<OneShot<()>>);

impl Stop {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(super) fn new(signal: Arc<OneShot<()>>) -> Self {
        Self(signal)
    }

    /// Waits until the client closes, for at most `timeout`; with `Duration::ZERO` it only looks.
    /// Returns whether it did.
    #[must_use]
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        self.0.wait(timeout).is_some()
    }
}

/// A thread a backend started with [`Context::spawn`](crate::custom::Context::spawn), joined when it drops.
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
    /// second time, and does nothing when called from the thread itself (a hook that closes the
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
