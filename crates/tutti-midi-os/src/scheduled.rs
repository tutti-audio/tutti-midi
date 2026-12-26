//! What an output has scheduled with the system and the system has not yet delivered.
//!
//! The system holds a message sent with a time ahead of its clock until then, and this crate
//! cannot ask it what it holds. So an output keeps the times it scheduled, and counts what is
//! still ahead of the client's clock when it closes: that is what it waits for, and what it counts
//! lost if it is dropped first.

use std::collections::BTreeMap;

use tutti_rt_lock::Mutex;
use tutti_ump::Instant;
use tutti_ump::tutti_units::Losses;

use crate::Error;
use crate::custom::{Context, OutputSink};

/// The packets scheduled for each time that has not come, at most `capacity` of them: each entry
/// holds at least one packet, so the map holds at most `capacity` entries.
#[derive(Debug)]
pub(super) struct Scheduled {
    due: BTreeMap<Instant, usize>,
    capacity: usize,
}

impl Scheduled {
    /// Nothing scheduled, with room for `capacity` packets ahead of the clock.
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            due: BTreeMap::new(),
            capacity,
        }
    }

    /// Notes that `packets` are to be scheduled for `at`, read at `now`, and returns whether they
    /// fit in the capacity with what is already ahead: if not, nothing is noted. Times that have
    /// come are forgotten first, so the map holds only what is ahead. A time that has come is not
    /// noted and always fits. [`release`](Self::release) takes back a note of packets the system
    /// then did not take.
    pub(super) fn reserve(&mut self, at: Instant, packets: usize, now: Instant) -> bool {
        self.forget(now);
        if at <= now {
            return true;
        }
        let pending: usize = self.due.values().sum();
        if packets > self.capacity.saturating_sub(pending) {
            return false;
        }
        *self.due.entry(at).or_insert(0) += packets;
        true
    }

    /// Takes back `packets` of those noted for `at`, which the system did not take.
    pub(super) fn release(&mut self, at: Instant, packets: usize) {
        if let Some(noted) = self.due.get_mut(&at) {
            *noted = noted.saturating_sub(packets);
            if *noted == 0 {
                self.due.remove(&at);
            }
        }
    }

    /// Forgets the times at or before `now`: the service has delivered those packets.
    fn forget(&mut self, now: Instant) {
        self.due.retain(|at, _| *at > now);
    }

    /// How many packets are scheduled for after `now`.
    pub(super) fn pending(&mut self, now: Instant) -> usize {
        self.forget(now);
        self.due.values().sum()
    }

    /// The latest time anything is scheduled for, if it is after `now`.
    pub(super) fn latest(&mut self, now: Instant) -> Option<Instant> {
        self.forget(now);
        self.due.keys().next_back().copied()
    }
}

/// Waits until the time of the latest packet in `scheduled`, at most the close timeout, by the
/// client's clock: the system delivers a packet at its time and reports no delivery. At the bound
/// it calls `unschedule`, counts what was ahead as lost and says so.
///
/// # Errors
///
/// [`Error::TimedOut`] with the count in `unsent`, if packets are still scheduled at the bound.
pub(crate) fn wait_for_schedule(
    scheduled: &Mutex<Scheduled>,
    context: &Context,
    sink: &OutputSink,
    unschedule: impl FnOnce(),
) -> Result<(), Error> {
    let timeout = context.settings().close_timeout;
    let now = context.now();
    let latest = scheduled.lock().latest(now);
    let Some(latest) = latest else {
        return Ok(());
    };
    let due = latest.saturating_duration_since(now);
    std::thread::sleep(due.min(timeout));
    if due <= timeout {
        return Ok(());
    }
    let pending = scheduled.lock().pending(context.now());
    unschedule();
    let lost = Losses::lost(pending as u64);
    sink.lose(lost);
    Err(Error::timed_out("the scheduled packets to be delivered").with_unsent(lost))
}

#[cfg(test)]
mod tests;
