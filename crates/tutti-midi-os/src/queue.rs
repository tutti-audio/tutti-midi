//! The bounded queue between a thread that delivers and the reader that calls `next_event`.
//!
//! It is a `VecDeque`: a first-in first-out ring, which `tutti_rt_capped_vec::CappedVec` is not.
//! It is made with room for its capacity and a push checks the length first, so it is never
//! grown, and neither a push nor a pop allocates. The producer is this crate's input thread, not
//! an audio thread, which is the case the engineering rule for `CappedVec` is about;
//! `tutti-network-midi-udp` keeps its events the same way.
//!
//! `tests/queue` includes this file by its path, to test the code the crate ships: it keeps no
//! `crate::` import.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;

use tutti_rt_lock::Mutex;
#[cfg(any(services_backend, winmm_backend))]
use tutti_rt_panic::{Fuse, Fused};
use tutti_ump::tutti_units::Losses;

/// The application's wake-up hook ([`Builder::notify`](crate::Builder::notify)).
#[derive(Clone)]
pub(crate) struct Notify(Arc<dyn Fn() + Send + Sync + 'static>);

impl Notify {
    pub(crate) fn new(hook: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(hook))
    }

    /// Calls the hook. The caller holds no lock of this crate.
    pub(crate) fn call(&self) {
        (self.0)();
    }

    /// Calls the hook from a thread that is the operating system's, not this crate's, and so has
    /// no `run_thread` to contain a panic. Returns whether the hook returned.
    #[cfg(any(services_backend, winmm_backend))]
    pub(crate) fn call_contained(&self) -> bool {
        !matches!(Fuse::new().run(|| self.call()), Fused::Panicked)
    }
}

impl fmt::Debug for Notify {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Notify(..)")
    }
}

/// What the lock guards.
struct Locked<T> {
    /// The items, oldest first. Made with room for the capacity and never grown past it.
    items: VecDeque<T>,
    /// The items a push refused because the queue was full.
    losses: Losses,
}

/// A first-in first-out queue of at most `capacity` items, under a [`Mutex`].
///
/// A push appends and a pop takes the oldest, each in constant time with the lock held a few
/// instructions. The ring is made with room for `capacity` items and a push past it is refused,
/// so neither a push nor a pop allocates after the queue is made. A refused push is counted in
/// [`losses`](Self::losses), under the lock.
pub(crate) struct Queue<T> {
    capacity: usize,
    locked: Mutex<Locked<T>>,
}

impl<T> Queue<T> {
    /// An empty queue that holds at most `capacity` items.
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            locked: Mutex::new(Locked {
                items: VecDeque::with_capacity(capacity),
                losses: Losses::ZERO,
            }),
        }
    }

    /// Appends `item`, or counts it lost if the queue holds `capacity` items. Returns whether it
    /// was kept.
    pub(crate) fn push(&self, item: T) -> bool {
        let mut locked = self.locked.lock();
        if locked.items.len() >= self.capacity {
            locked.losses += Losses::lost(1);
            return false;
        }
        locked.items.push_back(item);
        true
    }

    /// Counts `n` items lost that never reached the queue (unreadable data, a driver's error).
    pub(crate) fn lose(&self, n: u64) {
        self.locked.lock().losses += Losses::lost(n);
    }

    /// Removes and returns the oldest item, or `None` if the queue is empty. Never waits.
    pub(crate) fn pop(&self) -> Option<T> {
        self.locked.lock().items.pop_front()
    }

    /// The items lost so far: cumulative, never reset on read.
    pub(crate) fn losses(&self) -> Losses {
        self.locked.lock().losses
    }
}

impl<T> fmt::Debug for Queue<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Queue")
            .field("capacity", &self.capacity)
            .finish_non_exhaustive()
    }
}
