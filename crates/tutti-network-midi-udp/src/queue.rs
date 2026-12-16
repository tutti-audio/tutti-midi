//! [`Queue`]: the bounded queue a browser keeps Host events in until the application reads them.

use std::collections::VecDeque;
use tutti_units::Losses;

/// A first-in first-out queue of at most `cap` items whose room is taken when it is built.
///
/// It is a [`VecDeque`] made with `with_capacity(cap)` and never grown: a push to a full queue
/// refuses the item and counts it in [`lost`](Self::lost), so the queue never allocates after
/// construction.
#[derive(Debug)]
pub(crate) struct Queue<T> {
    items: VecDeque<T>,
    cap: usize,
    lost: Losses,
}

impl<T> Queue<T> {
    /// A queue that keeps at most `cap` items. `cap` must be at least 1.
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            items: VecDeque::with_capacity(cap),
            cap,
            lost: Losses::ZERO,
        }
    }

    /// Queues `item`, or counts it lost when the queue is full.
    pub(crate) fn push(&mut self, item: T) {
        if self.items.len() < self.cap {
            self.items.push_back(item);
        } else {
            self.lost += Losses::lost(1);
        }
    }

    /// Removes and returns the oldest item.
    pub(crate) fn pop(&mut self) -> Option<T> {
        self.items.pop_front()
    }

    /// What the queue has dropped so far.
    pub(crate) fn lost(&self) -> Losses {
        self.lost
    }

    /// The queued items, oldest first.
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.items.iter()
    }
}

#[cfg(test)]
mod tests;
