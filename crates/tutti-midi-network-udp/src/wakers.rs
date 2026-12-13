//! [`WakerSet`]: the futures waiting on a link, each woken by the next event or the end.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::Waker;

/// The place a waiting future holds in a [`WakerSet`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WakerId(u64);

/// The wakers of the futures waiting for an event, one per future.
///
/// A waker's drop can run arbitrary code, so no method drops one: what a call replaces or removes
/// is returned for the caller to drop once it holds no lock.
#[derive(Debug, Default)]
pub(crate) struct WakerSet {
    wakers: Vec<(WakerId, Waker)>,
    next: u64,
}

impl WakerSet {
    pub(crate) const fn new() -> Self {
        Self {
            wakers: Vec::new(),
            next: 0,
        }
    }

    /// Registers `waker` for the future that holds `slot`, which names its place from then on. A
    /// re-poll replaces the future's own waker; a waker taken by [`take_all_into`](Self::take_all_into) is
    /// registered again under the same id.
    #[must_use = "drop it after releasing the lock"]
    pub(crate) fn register(&mut self, slot: &mut Option<WakerId>, waker: &Waker) -> Option<Waker> {
        let id = *slot.get_or_insert_with(|| {
            self.next += 1;
            WakerId(self.next)
        });
        match self.wakers.iter_mut().find(|(held, _)| *held == id) {
            Some((_, held)) if held.will_wake(waker) => None,
            Some((_, held)) => Some(std::mem::replace(held, waker.clone())),
            None => {
                self.wakers.push((id, waker.clone()));
                None
            }
        }
    }

    /// Removes the waker registered under `id`.
    #[must_use = "drop it after releasing the lock"]
    pub(crate) fn forget(&mut self, id: WakerId) -> Option<Waker> {
        let at = self.wakers.iter().position(|(held, _)| *held == id)?;
        Some(self.wakers.swap_remove(at).1)
    }

    /// Appends every waker registered to `out`, for the caller to wake once it holds no lock. The
    /// set keeps its room, so the next registrations allocate nothing.
    pub(crate) fn take_all_into(&mut self, out: &mut Vec<Waker>) {
        out.extend(self.wakers.drain(..).map(|(_, waker)| waker));
    }
}

/// The room the wakers taken out of a [`WakerSet`] are collected in, kept between turns so waking
/// allocates nothing once it has grown to the number of waiting futures.
#[derive(Debug, Default)]
pub(crate) struct WakeBuffer {
    spare: Mutex<Vec<Waker>>,
}

impl WakeBuffer {
    pub(crate) const fn new() -> Self {
        Self {
            spare: Mutex::new(Vec::new()),
        }
    }

    /// An empty buffer, the one kept if there is one.
    pub(crate) fn take(&self) -> Vec<Waker> {
        std::mem::take(&mut *self.lock())
    }

    /// Wakes every waker of `wakers`, which the caller took out of the set under a lock and has
    /// released it since, and keeps the emptied buffer's room. A waker's code runs here, so no lock
    /// of the buffer is held while it does.
    pub(crate) fn wake(&self, mut wakers: Vec<Waker>) {
        wakers.drain(..).for_each(Waker::wake);
        let mut spare = self.lock();
        if spare.capacity() < wakers.capacity() {
            *spare = wakers;
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Waker>> {
        self.spare.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests;
