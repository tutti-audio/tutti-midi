//! How the thread waits: a park, which a wake ends, until what is due is near, then short sleeps,
//! and the [`Waker`] that wakes it.
//!
//! `park_timeout` returns at once when the thread is unparked, but on Windows a timeout of its own
//! is as coarse as the system's tick. `std::thread::sleep` is on a high-resolution timer there, but
//! nothing ends it early. So the thread parks while there is time to spare and sleeps in slices at
//! the end, looking again after each.
//!
//! A park ends on the thread's one token, which the application's code takes too if it parks, and
//! some of it runs on this thread (the hook). So a wake also sets a flag of its own, which the
//! thread reads before it parks.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::Thread;
use std::time::Duration;

/// More than one tick of Windows (15.6 ms), which a park may be late by.
const COARSE: Duration = Duration::from_millis(20);

/// The longest a wake waits for a sleep to end.
const SLICE: Duration = Duration::from_millis(1);

/// One wait of the thread, after which it looks at everything again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pause {
    /// Park for at most this long.
    Park(Duration),
    /// Sleep for this long.
    Sleep(Duration),
}

impl Pause {
    /// The wait when a packet is due in `due` (`None`: none is scheduled) and the ports are looked
    /// at again in `until_listing`. Only a packet is worth a precise wait: a listing may be a tick
    /// late.
    pub(super) fn new(due: Option<Duration>, until_listing: Duration) -> Self {
        match due {
            Some(due) if due <= COARSE => Self::Sleep(due.min(until_listing).min(SLICE)),
            Some(due) => Self::Park((due - COARSE).min(until_listing)),
            None => Self::Park(until_listing),
        }
    }
}

/// Ends the waits of one thread. A wake is never lost, whatever else takes the thread's token,
/// and takes no lock.
#[derive(Debug, Default)]
pub(super) struct Waker {
    /// The thread, once it runs. It puts itself here before it looks at anything, so a wake that
    /// finds none was for something the thread has yet to look at.
    thread: OnceLock<Thread>,
    /// Set by a wake that no park of the thread has answered.
    woken: AtomicBool,
}

impl Waker {
    /// Notes the thread that [`wake`](Self::wake) wakes. The first one noted stays.
    pub(super) fn set_running(&self, thread: Thread) {
        let _ = self.thread.set(thread);
    }

    /// Has the thread look again: its park ends, or its next one is skipped.
    pub(super) fn wake(&self) {
        self.woken.store(true, Ordering::Release);
        if let Some(thread) = self.thread.get() {
            thread.unpark();
        }
    }

    /// Waits as `pause` says, on the thread noted. A park is skipped if a wake came since the
    /// last one that was skipped or made; a sleep is short, and the thread looks again after it.
    pub(super) fn wait(&self, pause: Pause) {
        match pause {
            Pause::Park(time) => {
                // A wake after this read leaves the thread's token, which ends the park: nothing
                // else runs on the thread in between.
                if !self.woken.swap(false, Ordering::Acquire) {
                    std::thread::park_timeout(time);
                }
            }
            Pause::Sleep(time) => std::thread::sleep(time),
        }
    }
}

#[cfg(test)]
mod tests;
