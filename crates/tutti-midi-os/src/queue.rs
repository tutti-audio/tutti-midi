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

use tutti_rt_lock::Mutex;
use tutti_ump::tutti_units::Losses;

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
        let queue = Self {
            capacity,
            locked: Mutex::new(Locked {
                items: VecDeque::with_capacity(capacity),
                losses: Losses::ZERO,
            }),
        };
        // The first lock may allocate; a push or a pop never does.
        crate::warm::lock_once(&queue.locked);
        queue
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

    /// Counts `losses` of items that never reached the queue (unreadable data, a driver's error).
    pub(crate) fn lose(&self, losses: Losses) {
        self.locked.lock().losses += losses;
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
