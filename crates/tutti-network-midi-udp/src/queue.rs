//! [`Queue`]: the bounded queue a link or a browser keeps events in until the application reads
//! them.

use std::collections::VecDeque;
use tutti_units::Losses;

/// A first-in first-out queue of at most `cap` items whose room is taken when it is built.
///
/// It is a [`VecDeque`] made with `with_capacity(cap)` and never grown: a push finds the queue
/// full and either evicts or counts a loss, so the queue never allocates after construction. (A
/// `CappedVec` would shift every item on a pop from the front; this is O(1) there.)
///
/// Each item has a rank, and a higher rank is kept longer. An item that finds the queue full takes
/// the room of the oldest queued item of the lowest rank, provided that rank is no higher than its
/// own and its own is above 0; any other item is dropped. Every drop is counted in
/// [`lost`](Self::lost): `lost` for an item that was refused, `evicted` for one that was stored
/// and then discarded.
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

    /// Queues `item`, which `rank` ranks. When the queue is full it takes the room of the oldest
    /// item of the lowest rank if that rank is no higher than its own and its own is above 0, and
    /// is dropped otherwise.
    pub(crate) fn push(&mut self, item: T, rank: impl Fn(&T) -> u8) {
        if self.items.len() < self.cap {
            self.items.push_back(item);
            return;
        }
        let own = rank(&item);
        let lowest = self.items.iter().map(&rank).min().unwrap_or(own);
        match self.items.iter().position(|queued| rank(queued) == lowest) {
            Some(oldest) if own > 0 && lowest <= own => {
                self.items.remove(oldest);
                self.items.push_back(item);
                self.lost += Losses::evicted(1);
            }
            _ => self.lost += Losses::lost(1),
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
