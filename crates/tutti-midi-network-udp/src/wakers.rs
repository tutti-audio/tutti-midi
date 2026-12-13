//! [`WakerSet`]: the futures waiting on a link, each woken by the next event or the end.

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
    /// re-poll replaces the future's own waker; a waker taken by [`take_all`](Self::take_all) is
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

    /// Every waker registered, for the caller to wake once it holds no lock.
    #[must_use = "wake them after releasing the lock"]
    pub(crate) fn take_all(&mut self) -> Vec<Waker> {
        std::mem::take(&mut self.wakers)
            .into_iter()
            .map(|(_, waker)| waker)
            .collect()
    }
}

#[cfg(test)]
mod tests;
