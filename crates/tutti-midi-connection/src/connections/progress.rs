//! [`ThreadProgress`]: how the app and the thread of `Ports` wait for each other.

use std::time::Duration;

use tutti_midi_os::Error;
use tutti_rt_lock::{Condvar, Mutex};
use web_time::Instant;

#[derive(Default)]
pub(super) struct ThreadProgress {
    flags: Mutex<ProgressFlags>,
    changed: Condvar,
}

#[derive(Default)]
struct ProgressFlags {
    /// Whether the thread has something to look at.
    is_woken: bool,
    is_stopped: bool,
    has_ended: bool,
    /// Whether the system has listed its ports, or why it never will.
    ready: Option<Result<(), Error>>,
}

impl ThreadProgress {
    /// Lets the thread look at the ports.
    pub(super) fn wake(&self) {
        self.flags.lock().is_woken = true;
        self.changed.notify_all();
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.flags.lock().is_stopped
    }

    /// Stops the thread, and waits until it has ended, for at most `timeout`.
    pub(super) fn stop(&self, timeout: Duration) {
        let mut flags = self.flags.lock();
        flags.is_stopped = true;
        self.changed.notify_all();
        let is_running = |flags: &mut ProgressFlags| !flags.has_ended;
        let waited = self.changed.wait_timeout_while(flags, timeout, is_running);
        drop(waited);
    }

    pub(super) fn set_ended(&self) {
        self.flags.lock().has_ended = true;
        self.changed.notify_all();
    }

    pub(super) fn wait_until_ready(&self, timeout: Duration) -> Result<(), Error> {
        let flags = self.flags.lock();
        let (flags, _) = self
            .changed
            .wait_timeout_while(flags, timeout, |flags| flags.ready.is_none());
        let timed_out = || Err(Error::timed_out("the list of ports"));
        flags.ready.clone().unwrap_or_else(timed_out)
    }

    pub(super) fn set_ready(&self, ready: Result<(), Error>) {
        self.flags.lock().ready.get_or_insert(ready);
        self.changed.notify_all();
    }

    /// Waits until there is something to do, and returns whether that is to stop.
    pub(super) fn wait_for_change(&self, next_update: Option<Instant>) -> bool {
        let flags = self.flags.lock();
        let is_idle = |flags: &mut ProgressFlags| !flags.is_woken && !flags.is_stopped;
        let mut flags = match next_update {
            Some(at) => {
                let timeout = at.saturating_duration_since(Instant::now());
                self.changed.wait_timeout_while(flags, timeout, is_idle).0
            }
            None => self.changed.wait_while(flags, is_idle),
        };
        flags.is_woken = false;
        flags.is_stopped
    }
}
