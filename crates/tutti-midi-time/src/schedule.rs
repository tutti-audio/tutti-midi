//! [`Schedule`]: packets that wait for their time.

use std::collections::VecDeque;

use tutti_ump::{Instant, Ump};

/// Packets to be sent together at one time.
///
/// [`Schedule::take_due`] returns these.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Entry<P> {
    /// When to send them.
    pub due_at: Instant,
    /// What you gave [`push`](Schedule::push) with them, such as where they go.
    pub tag: P,
    /// The packets, in the order given.
    pub packets: Vec<Ump>,
}

/// Packets waiting to be sent, earliest first.
///
/// Put packets in with [`push`](Self::push) and take them out with [`take_due`](Self::take_due).
/// Each call of `push` also takes a *tag*, any value you like, which comes back with its packets;
/// use `()` if you need none.
///
/// The capacity counts packets, not calls. A `push` that does not fit is refused whole, so memory
/// stays bounded. The schedule reads no clock: you pass the time in.
///
/// # Examples
///
/// Packets come out in time order, whatever order they went in:
///
/// ```
/// use tutti_midi_time::Schedule;
/// use tutti_ump::{Instant, Ump};
///
/// let packet = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
/// let mut schedule: Schedule<&str> = Schedule::new(2);
/// schedule.push(Instant::from_micros(20), "second", &[packet]).unwrap();
/// schedule.push(Instant::from_micros(10), "first", &[packet]).unwrap();
///
/// // Full: the packets of a refused call come back.
/// assert_eq!(schedule.push(Instant::from_micros(30), "third", &[packet]), Err(vec![packet]));
///
/// let now = Instant::from_micros(25);
/// assert_eq!(schedule.take_due(now).unwrap().tag, "first");
/// assert_eq!(schedule.take_due(now).unwrap().tag, "second");
/// assert!(schedule.take_due(now).is_none());
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule<P = ()> {
    entries: VecDeque<Entry<P>>,
    packets: usize,
    capacity: usize,
}

impl<P> Schedule<P> {
    /// Creates an empty schedule that takes at most `capacity` packets.
    ///
    /// It allocates nothing until the first [`push`](Self::push).
    ///
    /// # Examples
    ///
    /// See the [type's example](Self#examples).
    #[must_use]
    pub const fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            packets: 0,
            capacity,
        }
    }

    /// Schedules `packets` to be sent at `at`, with `tag`.
    ///
    /// Entries for the same time keep the order they were pushed in. Pushing no packets does nothing
    /// and succeeds, even when the schedule is full. It allocates a copy of the packets.
    ///
    /// # Errors
    ///
    /// Returns all the packets, and schedules none, if they would pass the capacity.
    ///
    /// # Examples
    ///
    /// See the [type's example](Self#examples).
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

    /// Returns the time of the earliest entry, or `None` if the schedule is empty.
    ///
    /// Sleep until then before calling [`take_due`](Self::take_due).
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.entries.front().map(|entry| entry.due_at)
    }

    /// Removes and returns the earliest entry whose time is `now` or earlier.
    ///
    /// Call it until it returns `None`: several entries may be due.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_time::Schedule;
    /// use tutti_ump::{Instant, Ump};
    ///
    /// let mut schedule: Schedule = Schedule::new(4);
    /// let due = Instant::from_micros(10);
    /// schedule.push(due, (), &[Ump::masked([0x2090_3C64, 0, 0, 0])]).unwrap();
    ///
    /// assert!(schedule.take_due(Instant::from_micros(9)).is_none());
    /// assert_eq!(schedule.take_due(due).map(|entry| entry.due_at), Some(due));
    /// assert!(schedule.is_empty());
    /// ```
    pub fn take_due(&mut self, now: Instant) -> Option<Entry<P>> {
        if self.deadline()? > now {
            return None;
        }
        let entry = self.entries.pop_front()?;
        self.packets -= entry.packets.len();
        Some(entry)
    }

    /// Removes every entry, and returns how many packets they had.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_time::Schedule;
    /// use tutti_ump::{Instant, Ump};
    ///
    /// let mut schedule: Schedule = Schedule::new(4);
    /// let packet = Ump::masked([0x2090_3C64, 0, 0, 0]);
    /// schedule.push(Instant::from_micros(10), (), &[packet, packet]).unwrap();
    /// assert_eq!((schedule.len(), schedule.remaining_capacity()), (2, 2));
    /// assert_eq!(schedule.clear(), 2);
    /// assert_eq!((schedule.len(), schedule.remaining_capacity()), (0, 4));
    /// ```
    pub fn clear(&mut self) -> usize {
        self.entries.clear();
        std::mem::take(&mut self.packets)
    }

    /// Returns how many more packets fit.
    #[must_use]
    pub const fn remaining_capacity(&self) -> usize {
        self.capacity - self.packets
    }

    /// Returns how many packets are scheduled, not how many entries.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.packets
    }

    /// Returns `true` if no packet is scheduled.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.packets == 0
    }
}

#[cfg(test)]
mod tests;
