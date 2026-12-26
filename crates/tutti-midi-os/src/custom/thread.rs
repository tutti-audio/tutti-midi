//! [`SpawnedThread`] and [`Stop`]: a thread a backend starts and the signal that ends it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{JoinHandle, ThreadId};
use std::time::Duration;

use tutti_rt_lock::Mutex;

use crate::Error;
use crate::one_shot::OneShot;

/// A flag that is set when the client closes or ends with an error.
///
/// [`Context::spawn`](crate::custom::Context::spawn) gives one to each thread it starts. A thread
/// that sleeps waits with [`wait_timeout`](Self::wait_timeout). One that is blocked elsewhere, such
/// as polling a descriptor, must be woken by
/// [`ClientInterface::close`](crate::custom::ClientInterface::close). A thread that ignores the
/// flag cannot hang the close, because [`SpawnedThread::join`] gives up after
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

    /// Waits up to `timeout` for the flag, and returns `true` if it is set.
    ///
    /// It returns as soon as the flag is set. With `Duration::ZERO` it only looks. See
    /// [`Context::spawn`](crate::custom::Context::spawn) for an example.
    #[must_use]
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        self.0.wait(timeout).is_some()
    }
}

/// A thread started with [`Context::spawn`](crate::custom::Context::spawn).
///
/// It is joined when this value is dropped, or earlier by [`join`](Self::join).
///
/// `SpawnedThread` is `Send` and `Sync`.
#[derive(Debug)]
pub struct SpawnedThread {
    /// The handle, until a join that saw the thread end takes it.
    handle: Mutex<Option<JoinHandle<()>>>,
    id: ThreadId,
    ended: Arc<OneShot<()>>,
    bound: Duration,
    /// Whether a join reached the bound.
    timed_out: AtomicBool,
}

impl SpawnedThread {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(super) fn new(handle: JoinHandle<()>, ended: Arc<OneShot<()>>, bound: Duration) -> Self {
        Self {
            id: handle.thread().id(),
            handle: Mutex::new(Some(handle)),
            ended,
            bound,
            timed_out: AtomicBool::new(false),
        }
    }

    /// Waits for the thread to end, for at most
    /// [`Settings::close_timeout`](crate::custom::Settings::close_timeout). It returns at once for
    /// a thread that has ended, and does nothing when called from the thread itself (a function set
    /// with `Builder::notify` that closes the client runs on the backend's thread), so a thread
    /// never waits for itself; a call from another thread still waits.
    ///
    /// The thread ends when the client is closed and the backend has woken it, or when it waits
    /// on its [`Stop`].
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if the thread has not ended at the bound. It is left running, and a
    /// later `join` waits for it again.
    pub fn join(&self) -> Result<(), Error> {
        self.join_within(self.bound)
    }

    fn join_within(&self, bound: Duration) -> Result<(), Error> {
        if self.id == std::thread::current().id() {
            return Ok(());
        }
        if self.ended.wait(bound).is_none() {
            self.timed_out.store(true, Ordering::Relaxed);
            return Err(Error::timed_out("a thread of the backend to end"));
        }
        // The lock stays taken across the join, so a second call returns after the thread is gone.
        let mut handle = self.handle.lock();
        if let Some(handle) = handle.take() {
            // A panic of the body was caught and recorded as the client's error.
            let _ = handle.join();
        }
        Ok(())
    }
}

impl Drop for SpawnedThread {
    /// Joins the thread, for at most the close timeout: a backend wakes it first. After a
    /// [`join`](Self::join) that reached the bound it does not wait that long again: it joins a
    /// thread that has ended since and leaves one that has not.
    fn drop(&mut self) {
        let bound = if self.timed_out.load(Ordering::Relaxed) {
            Duration::ZERO
        } else {
            self.bound
        };
        let _ = self.join_within(bound);
    }
}
