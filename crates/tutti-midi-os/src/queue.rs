//! The bounded queue between a thread that delivers and the reader that calls `next_event`.

use std::fmt;
use std::sync::Arc;

use tutti_rt_capped_vec::CappedVec;
use tutti_rt_lock::Mutex;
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
}

impl fmt::Debug for Notify {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Notify(..)")
    }
}

/// What the lock guards.
struct Locked<T> {
    /// What the delivering thread has pushed since the last swap, oldest first.
    inbox: CappedVec<T>,
    /// What the reader owns: the items of an earlier swap, reversed, so a pop takes the oldest.
    outbox: CappedVec<T>,
    /// The items a push refused because the queue was full.
    losses: Losses,
}

/// A first-in first-out queue of at most `capacity` items, under a [`Mutex`].
///
/// The delivering thread pushes into an inbox. The reader swaps it with its own outbox when the
/// outbox is empty, reverses it and pops, so a push is O(1), the lock is held a few
/// instructions, and neither a push nor a pop allocates after the queue is made. A push past the
/// capacity is refused and counted in [`losses`](Self::losses), under the lock. Both are
/// `CappedVec`s of the capacity, made when the queue is.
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
                inbox: CappedVec::with_capacity(capacity),
                outbox: CappedVec::with_capacity(capacity),
                losses: Losses::ZERO,
            }),
        }
    }

    /// Appends `item`, or counts it lost if the queue holds `capacity` items. Returns whether it
    /// was kept.
    pub(crate) fn push(&self, item: T) -> bool {
        let mut locked = self.locked.lock();
        if locked.inbox.len() + locked.outbox.len() >= self.capacity {
            locked.losses += Losses::lost(1);
            return false;
        }
        // Room was checked above, so the inbox takes it.
        locked.inbox.push_within_capacity(item).is_ok()
    }

    /// Counts `n` items lost that never reached the queue (unreadable data, a driver's error).
    pub(crate) fn lose(&self, n: u64) {
        self.locked.lock().losses += Losses::lost(n);
    }

    /// Removes and returns the oldest item, or `None` if the queue is empty. Never waits.
    pub(crate) fn pop(&self) -> Option<T> {
        let mut guard = self.locked.lock();
        let locked = &mut *guard;
        if locked.outbox.is_empty() {
            std::mem::swap(&mut locked.inbox, &mut locked.outbox);
            locked.outbox.as_mut_slice().reverse();
        }
        locked.outbox.pop()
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

#[cfg(test)]
mod tests;
