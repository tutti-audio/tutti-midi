//! [`Queue`]: the bounded queue a link or a browser holds events in until the application reads
//! them.

use std::collections::VecDeque;
use tutti_units::Losses;

/// A first-in first-out queue of at most `cap` items whose room is taken when it is built.
///
/// It is a [`VecDeque`] made with `with_capacity(cap)` and never grown: a push finds the queue
/// full and either evicts or counts a loss, so no call allocates, whichever thread makes it. (A
/// `CappedVec` would shift every item on a pop from the front; this is O(1) there.)
///
/// An item the caller protects is never dropped for want of room: it takes the room of the oldest
/// item that is not protected, or of the oldest item when every one is. Any other item that finds
/// the queue full is dropped. Every drop is counted in [`lost`](Self::lost): `lost` for an item
/// that was refused, `evicted` for one that was stored and then discarded.
#[derive(Debug)]
pub(crate) struct Queue<T> {
    items: VecDeque<T>,
    cap: usize,
    lost: Losses,
}

impl<T> Queue<T> {
    /// A queue that holds at most `cap` items. `cap` must be at least 1.
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            items: VecDeque::with_capacity(cap),
            cap,
            lost: Losses::ZERO,
        }
    }

    /// Queues `item`. When the queue is full, a `protected` item evicts and any other is dropped.
    pub(crate) fn push(&mut self, item: T, protected: impl Fn(&T) -> bool) {
        if self.items.len() < self.cap {
            self.items.push_back(item);
        } else if protected(&item) {
            let oldest_unprotected = self.items.iter().position(|held| !protected(held));
            self.items.remove(oldest_unprotected.unwrap_or(0));
            self.items.push_back(item);
            self.lost += Losses::evicted(1);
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

    /// The items held, oldest first.
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.items.iter()
    }
}

#[cfg(test)]
mod tests;
