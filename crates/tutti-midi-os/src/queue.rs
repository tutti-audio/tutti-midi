//! The bounded queue between a thread that delivers and the reader that calls `next_event`.
//!
//! It is a `crossbeam_queue::ArrayQueue`, which takes its room when it is made and whose `push`
//! and `pop` never allocate and never wait: a push to a full queue gives the item back. The thread
//! that delivers is this crate's input thread, not an audio thread. What the queue refuses is
//! counted in a [`SharedCounterWriter`] beside it.

use crossbeam_queue::ArrayQueue;
use tutti_rt_metrics::{SharedCounterWriter, shared_counter};
use tutti_ump::tutti_units::Losses;

/// A bounded first-in first-out queue that counts the items it refused.
#[derive(Debug)]
pub(crate) struct LossyQueue<T> {
    queue: ArrayQueue<T>,
    lost: SharedCounterWriter<Losses>,
}

impl<T> LossyQueue<T> {
    /// A queue that holds at most `capacity` items. `capacity` must be at least 1.
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            queue: ArrayQueue::new(capacity),
            lost: shared_counter().0,
        }
    }

    /// Appends `item`, or counts it lost if the queue is full. Returns whether it was kept.
    pub(crate) fn push_or_lose(&self, item: T) -> bool {
        if self.queue.push(item).is_err() {
            self.lose(Losses::lost(1));
            return false;
        }
        true
    }

    /// Removes and returns the oldest item.
    pub(crate) fn pop(&self) -> Option<T> {
        self.queue.pop()
    }

    /// Counts `losses` of items that never reached the queue.
    pub(crate) fn lose(&self, losses: Losses) {
        self.lost.add(losses);
    }

    /// The items lost so far: cumulative, never reset on read.
    pub(crate) fn losses(&self) -> Losses {
        self.lost.reader().get()
    }
}
