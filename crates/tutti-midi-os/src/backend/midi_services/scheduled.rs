//! What an output has scheduled with the service and the service has not yet delivered.
//!
//! The service holds a message sent with a time ahead of its clock until then, and this crate
//! cannot ask it what it holds. So an output keeps the times it scheduled, and counts what is
//! still ahead of the client's clock when it closes: that is what it waits for, and what it counts
//! lost if it is dropped first.

use std::collections::BTreeMap;

use tutti_ump::Instant;

/// The packets scheduled for each time that has not come.
#[derive(Debug, Default)]
pub(super) struct Scheduled {
    due: BTreeMap<Instant, usize>,
}

impl Scheduled {
    /// Notes that `packets` are scheduled for `at`, read at `now`. Times that have come are
    /// forgotten first, so the map holds only what is ahead. A time that has come is not noted.
    pub(super) fn add(&mut self, at: Instant, packets: usize, now: Instant) {
        self.forget(now);
        if at > now {
            *self.due.entry(at).or_insert(0) += packets;
        }
    }

    /// Forgets the times at or before `now`: the service has delivered those packets.
    fn forget(&mut self, now: Instant) {
        self.due.retain(|at, _| *at > now);
    }

    /// How many packets are scheduled for after `now`.
    pub(super) fn ahead(&mut self, now: Instant) -> usize {
        self.forget(now);
        self.due.values().sum()
    }

    /// The latest time anything is scheduled for, if it is after `now`.
    pub(super) fn latest(&mut self, now: Instant) -> Option<Instant> {
        self.forget(now);
        self.due.keys().next_back().copied()
    }
}

#[cfg(test)]
mod tests;
