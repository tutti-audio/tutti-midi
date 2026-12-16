//! [`Schedule`]: the UMP packets of `send_at` that wait for their time. A pure value: it takes the
//! instants it is asked about and reads no clock.

use std::collections::VecDeque;
use std::net::SocketAddr;
use tutti_ump::{Instant, Ump};

/// UMP packets that go out together at `at`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Entry {
    /// When they are sent.
    pub(super) at: Instant,
    /// The Client they go to; `None` for a Client link, whose peer is its Host.
    pub(super) peer: Option<SocketAddr>,
    pub(super) packets: Vec<Ump>,
}

/// The entries waiting for their time, earliest first, and how many UMP packets they contain in
/// all, which never passes the capacity.
#[derive(Debug)]
pub(super) struct Schedule {
    entries: VecDeque<Entry>,
    packets: usize,
    capacity: usize,
}

impl Schedule {
    pub(super) const fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            packets: 0,
            capacity,
        }
    }

    /// Schedules `packets` for `at`, after every entry scheduled for the same time or an earlier one.
    ///
    /// # Errors
    ///
    /// If the entries would schedule more than the capacity, nothing is scheduled and every packet comes
    /// back.
    pub(super) fn push(
        &mut self,
        at: Instant,
        peer: Option<SocketAddr>,
        packets: &[Ump],
    ) -> Result<(), Vec<Ump>> {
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
                peer,
                packets: packets.to_vec(),
            },
        );
        self.packets += packets.len();
        Ok(())
    }

    /// The time of the earliest entry.
    pub(super) fn next_due(&self) -> Option<Instant> {
        self.entries.front().map(|entry| entry.at)
    }

    /// Removes and returns the earliest entry if its time is `now` or past.
    pub(super) fn take_due(&mut self, now: Instant) -> Option<Entry> {
        if self.next_due()? > now {
            return None;
        }
        let entry = self.entries.pop_front()?;
        self.packets -= entry.packets.len();
        Some(entry)
    }

    /// Removes every entry and returns how many UMP packets they contained.
    pub(super) fn discard(&mut self) -> usize {
        self.entries.clear();
        std::mem::take(&mut self.packets)
    }

    /// How many UMP packets are scheduled.
    pub(super) const fn len(&self) -> usize {
        self.packets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(micros: u64) -> Instant {
        Instant::from_micros(micros)
    }

    fn note(n: u32) -> Ump {
        tutti_midi_testing::note_on(
            tutti_ump::midi1::MidiChannel::new(0).unwrap(),
            u8::try_from(n).unwrap(),
            0xFFFF,
        )
    }

    fn peer() -> Option<SocketAddr> {
        Some("127.0.0.1:9".parse().unwrap())
    }

    #[test]
    fn an_entry_is_taken_at_its_time_and_not_before() {
        let mut scheduled = Schedule::new(8);
        scheduled.push(at(100), None, &[note(1)]).unwrap();
        assert_eq!(scheduled.next_due(), Some(at(100)));
        assert_eq!(scheduled.take_due(at(99)), None);
        assert_eq!(scheduled.len(), 1);
        let entry = scheduled.take_due(at(100)).unwrap();
        assert_eq!(entry.packets, [note(1)]);
        assert_eq!(scheduled.len(), 0);
        assert_eq!(scheduled.next_due(), None);
    }

    #[test]
    fn a_time_already_past_is_due_at_once() {
        let mut scheduled = Schedule::new(8);
        scheduled.push(at(5), peer(), &[note(1)]).unwrap();
        assert_eq!(scheduled.take_due(at(1_000)).unwrap().peer, peer());
    }

    #[test]
    fn entries_come_out_by_time_and_those_of_one_time_in_the_order_pushed() {
        let mut scheduled = Schedule::new(8);
        scheduled.push(at(30), None, &[note(3)]).unwrap();
        scheduled.push(at(10), None, &[note(1)]).unwrap();
        scheduled.push(at(30), None, &[note(4)]).unwrap();
        scheduled.push(at(20), None, &[note(2)]).unwrap();
        let order: Vec<_> = std::iter::from_fn(|| scheduled.take_due(at(100)))
            .map(|entry| entry.packets[0])
            .collect();
        assert_eq!(order, [note(1), note(2), note(3), note(4)]);
    }

    #[test]
    fn past_the_capacity_every_packet_of_the_call_comes_back_and_nothing_is_kept() {
        let mut scheduled = Schedule::new(3);
        scheduled.push(at(1), None, &[note(1), note(2)]).unwrap();
        let refused = scheduled
            .push(at(2), None, &[note(3), note(4)])
            .expect_err("two more do not fit in one left");
        assert_eq!(refused, [note(3), note(4)]);
        assert_eq!(scheduled.len(), 2);
        // One does fit, and the room a taken entry frees is reusable.
        scheduled.push(at(2), None, &[note(5)]).unwrap();
        assert_eq!(scheduled.len(), 3);
        scheduled.take_due(at(1)).unwrap();
        scheduled.push(at(3), None, &[note(3), note(4)]).unwrap();
        assert_eq!(scheduled.len(), 3);
    }

    #[test]
    fn a_zero_capacity_refuses_everything_and_an_empty_call_keeps_nothing() {
        let mut scheduled = Schedule::new(0);
        assert_eq!(scheduled.push(at(1), None, &[note(1)]), Err(vec![note(1)]));
        assert_eq!(scheduled.push(at(1), None, &[]), Ok(()));
        assert_eq!(scheduled.next_due(), None);
    }
}
