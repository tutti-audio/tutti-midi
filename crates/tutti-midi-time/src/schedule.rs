//! [`Schedule`]: the UMP packets of a `send_at` that wait for their time.

use std::collections::VecDeque;

use tutti_ump::{Instant, Ump};

/// UMP packets that go out together at `due_at`, with the tag they were scheduled with.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Entry<P> {
    /// When they are sent.
    pub due_at: Instant,
    /// What the caller scheduled them with: for example the address they go to.
    pub tag: P,
    /// The packets.
    pub packets: Vec<Ump>,
}

/// The entries waiting for their time, earliest first, and how many UMP packets they contain in
/// all, which never passes the capacity.
///
/// A pure value: it takes the instants it is asked about and reads no clock.
///
/// # Examples
///
/// ```
/// use tutti_midi_time::Schedule;
/// use tutti_ump::{Instant, Ump};
///
/// let packet = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
/// let mut schedule: Schedule<&str> = Schedule::new(2);
/// schedule.push(Instant::from_micros(20), "second", &[packet]).unwrap();
/// schedule.push(Instant::from_micros(10), "first", &[packet]).unwrap();
/// // Past the capacity every packet of the call comes back.
/// assert_eq!(schedule.push(Instant::from_micros(30), "third", &[packet]), Err(vec![packet]));
/// assert_eq!(schedule.take_due(Instant::from_micros(25)).unwrap().tag, "first");
/// assert_eq!(schedule.take_due(Instant::from_micros(25)).unwrap().tag, "second");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule<P = ()> {
    entries: VecDeque<Entry<P>>,
    packets: usize,
    capacity: usize,
}

impl<P> Schedule<P> {
    /// An empty schedule that takes at most `capacity` UMP packets.
    #[must_use]
    pub const fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            packets: 0,
            capacity,
        }
    }

    /// Schedules `packets` for `at` with `tag`, after every entry scheduled for the same time or an
    /// earlier one.
    ///
    /// An empty `packets` schedules nothing and returns `Ok(())`, whatever the capacity.
    ///
    /// # Errors
    ///
    /// If the entries would contain more than the capacity, nothing is scheduled and every packet
    /// comes back.
    pub fn push(&mut self, at: Instant, tag: P, packets: &[Ump]) -> Result<(), Vec<Ump>> {
        if packets.is_empty() {
            return Ok(());
        }
        if self.capacity - self.packets < packets.len() {
            return Err(packets.to_vec());
        }
        let place = self.entries.partition_point(|entry| entry.due_at <= at);
        self.entries.insert(
            place,
            Entry {
                due_at: at,
                tag,
                packets: packets.to_vec(),
            },
        );
        self.packets += packets.len();
        Ok(())
    }

    /// The time of the earliest entry.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.entries.front().map(|entry| entry.due_at)
    }

    /// Removes and returns the earliest entry if its time is `now` or past.
    pub fn take_due(&mut self, now: Instant) -> Option<Entry<P>> {
        if self.deadline()? > now {
            return None;
        }
        let entry = self.entries.pop_front()?;
        self.packets -= entry.packets.len();
        Some(entry)
    }

    /// Removes every entry, and returns how many UMP packets they contained.
    pub fn clear(&mut self) -> usize {
        self.entries.clear();
        std::mem::take(&mut self.packets)
    }

    /// How many more UMP packets the schedule takes.
    #[must_use]
    pub const fn remaining_capacity(&self) -> usize {
        self.capacity - self.packets
    }

    /// How many UMP packets are scheduled.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.packets
    }

    /// Whether no UMP packet is scheduled.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.packets == 0
    }
}

#[cfg(test)]
mod tests;
