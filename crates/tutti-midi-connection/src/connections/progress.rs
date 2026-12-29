//! [`ThreadProgress`]: how the app and the thread of `Ports` wait for each other.

use std::collections::BTreeMap;
use std::task::{Poll, Waker};
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::time::Duration;

use tutti_midi_os::Error;
use tutti_rt_lock::{Condvar, Mutex};
use tutti_rt_panic::catch;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use web_time::Instant;

#[derive(Default)]
pub(crate) struct ThreadProgress {
    flags: Mutex<ProgressFlags>,
    changed: Condvar,
}

#[derive(Default)]
struct ProgressFlags {
    /// Whether the thread has something to look at.
    is_woken: bool,
    is_stopped: bool,
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    has_ended: bool,
    /// Whether the system has listed its ports, or why it never will.
    ready: Option<Result<(), Error>>,
    /// The wakers of the futures that wait for `ready`, each under its own key.
    waiting_wakers: BTreeMap<u64, Waker>,
    last_key: u64,
}

impl ThreadProgress {
    /// Lets the thread look at the ports.
    pub(super) fn wake(&self) {
        self.flags.lock().is_woken = true;
        self.changed.notify_all();
    }

    /// Whether the system has listed its ports.
    pub(super) fn is_ready(&self) -> bool {
        matches!(self.flags.lock().ready, Some(Ok(())))
    }

    /// Says that it is to close the ports.
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    pub(super) fn stop(&self) {
        self.set_ready(Err(Error::Closed));
        self.flags.lock().is_stopped = true;
    }

    /// Returns why the system failed, if it has.
    pub(super) fn system_failure(&self) -> Option<Error> {
        match &self.flags.lock().ready {
            Some(Err(error)) if !matches!(error, Error::Closed) => Some(error.clone()),
            _ => None,
        }
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.flags.lock().is_stopped
    }

    /// Stops the thread, and waits until it has ended, for at most `timeout`.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(super) fn stop(&self, timeout: Duration) {
        self.set_ready(Err(Error::Closed));
        let mut flags = self.flags.lock();
        flags.is_stopped = true;
        self.changed.notify_all();
        let is_running = |flags: &mut ProgressFlags| !flags.has_ended;
        let waited = self.changed.wait_timeout_while(flags, timeout, is_running);
        drop(waited);
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(super) fn mark_thread_ended(&self) {
        self.flags.lock().has_ended = true;
        self.changed.notify_all();
    }

    /// Waits for the answer of [`set_ready`](Self::set_ready), for at most `timeout` if one is
    /// given.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(crate) fn wait_until_ready(&self, timeout: Option<Duration>) -> Result<(), Error> {
        let flags = self.flags.lock();
        let is_waiting = |flags: &mut ProgressFlags| flags.ready.is_none();
        let flags = match timeout {
            Some(timeout) => {
                self.changed
                    .wait_timeout_while(flags, timeout, is_waiting)
                    .0
            }
            None => self.changed.wait_while(flags, is_waiting),
        };
        let timed_out = || Err(Error::timed_out("the list of ports"));
        flags.ready.clone().unwrap_or_else(timed_out)
    }

    /// As [`wait_until_ready`](Self::wait_until_ready), for a future. `key` is where its waker is
    /// kept.
    pub(crate) fn poll_ready(
        &self,
        key: &mut Option<u64>,
        waker: &Waker,
    ) -> Poll<Result<(), Error>> {
        // Cloning and dropping a waker runs code of the executor, so neither is done under the
        // lock.
        let waker = waker.clone();
        let mut flags = self.flags.lock();
        if let Some(ready) = &flags.ready {
            return Poll::Ready(ready.clone());
        }
        let key = *key.get_or_insert_with(|| {
            flags.last_key += 1;
            flags.last_key
        });
        let replaced = flags.waiting_wakers.insert(key, waker);
        drop(flags);
        drop(replaced);
        Poll::Pending
    }

    /// Drops the waker of a future that is dropped.
    pub(crate) fn remove_waker(&self, key: u64) {
        let removed = self.flags.lock().waiting_wakers.remove(&key);
        drop(removed);
    }

    /// Answers those who wait for the list of ports. The first answer stays, except that a
    /// failure of the system replaces `Ok`.
    pub(super) fn set_ready(&self, ready: Result<(), Error>) {
        let mut flags = self.flags.lock();
        let is_new_answer = match &flags.ready {
            None => true,
            Some(Ok(())) => !matches!(ready, Ok(()) | Err(Error::Closed)),
            Some(Err(_)) => false,
        };
        if !is_new_answer {
            return;
        }
        flags.ready = Some(ready);
        let waiting_wakers = std::mem::take(&mut flags.waiting_wakers);
        drop(flags);
        self.changed.notify_all();
        for waker in waiting_wakers.into_values() {
            // One that panics must not keep the others from being woken.
            let _ = catch(|| waker.wake());
        }
    }

    /// Waits until there is something to do, at the latest until `until` if it is given. A stop
    /// is something to do until the thread knows of it, which `is_closing` says.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(super) fn wait_for_change(&self, until: Option<Instant>, is_closing: bool) {
        let flags = self.flags.lock();
        let is_idle =
            |flags: &mut ProgressFlags| !flags.is_woken && (is_closing || !flags.is_stopped);
        let mut flags = match until {
            Some(until) => {
                let timeout = until.saturating_duration_since(Instant::now());
                self.changed.wait_timeout_while(flags, timeout, is_idle).0
            }
            None => self.changed.wait_while(flags, is_idle),
        };
        flags.is_woken = false;
    }
}
