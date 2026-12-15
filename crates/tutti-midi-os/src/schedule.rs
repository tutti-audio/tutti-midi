//! [`Schedule`]: the UMP packets of `send_at` that wait for their time, for a backend whose
//! operating system takes no time on a send (WinMM). A pure value: it takes the instants it is
//! asked about and reads no clock.

use std::collections::VecDeque;

use tutti_ump::{Instant, Ump};

/// UMP packets that go out together at `at`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// When they are sent.
    pub(crate) at: Instant,
    pub(crate) packets: Vec<Ump>,
}

/// The entries waiting for their time, earliest first, and how many UMP packets they hold in
/// all, which never passes the capacity.
#[derive(Debug)]
pub(crate) struct Schedule {
    entries: VecDeque<Entry>,
    packets: usize,
    capacity: usize,
}

impl Schedule {
    pub(crate) const fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            packets: 0,
            capacity,
        }
    }

    /// Schedules `packets` for `at`, after every entry scheduled for the same time or an earlier
    /// one.
    ///
    /// # Errors
    ///
    /// If the entries would hold more than the capacity, nothing is scheduled and every packet
    /// comes back.
    pub(crate) fn push(&mut self, at: Instant, packets: &[Ump]) -> Result<(), Vec<Ump>> {
        if packets.is_empty() {
            return Ok(());
        }
        if self.capacity - self.packets < packets.len() {
            return Err(packets.to_vec());
        }
        let place = self.entries.partition_point(|entry| entry.at <= at);
        self.entries.insert(
            place,
            Entry {
                at,
                packets: packets.to_vec(),
            },
        );
        self.packets += packets.len();
        Ok(())
    }

    /// The time of the earliest entry.
    pub(crate) fn next_due(&self) -> Option<Instant> {
        self.entries.front().map(|entry| entry.at)
    }

    /// Removes and returns the earliest entry if its time is `now` or past.
    pub(crate) fn take_due(&mut self, now: Instant) -> Option<Entry> {
        if self.next_due()? > now {
            return None;
        }
        let entry = self.entries.pop_front()?;
        self.packets -= entry.packets.len();
        Some(entry)
    }

    /// Removes every entry, and returns how many packets they held.
    pub(crate) fn discard(&mut self) -> usize {
        self.entries.clear();
        std::mem::take(&mut self.packets)
    }

    /// How many more packets the schedule takes.
    pub(crate) const fn room(&self) -> usize {
        self.capacity - self.packets
    }

    /// How many UMP packets are scheduled.
    pub(crate) const fn len(&self) -> usize {
        self.packets
    }
}

#[cfg(test)]
mod tests;
