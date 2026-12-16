use tutti_ump::Message;
use tutti_ump::midi1::{MidiChannel, channel_voice::NoteNumber};
use tutti_ump::midi2::{ChannelVoice, Velocity};

use super::*;

fn at(micros: u64) -> Instant {
    Instant::from_micros(micros)
}

/// A MIDI 2.0 Note On at full velocity on the first channel of the first Group.
fn note(n: u32) -> Ump {
    Message::midi2(
        MidiChannel::new(0).unwrap(),
        ChannelVoice::note_on(
            NoteNumber::new(u8::try_from(n).unwrap()).unwrap(),
            Velocity::new(0xFFFF),
        ),
    )
    .into()
}

#[test]
fn an_entry_is_taken_at_its_time_and_not_before() {
    let mut scheduled = Schedule::new(8);
    scheduled.push(at(100), (), &[note(1)]).unwrap();
    assert_eq!(scheduled.next_due(), Some(at(100)));
    assert_eq!(scheduled.take_due(at(99)), None);
    assert_eq!(scheduled.len(), 1);
    let entry = scheduled.take_due(at(100)).unwrap();
    assert_eq!(entry.packets, [note(1)]);
    assert_eq!(scheduled.len(), 0);
    assert!(scheduled.is_empty());
    assert_eq!(scheduled.next_due(), None);
}

#[test]
fn a_time_already_past_is_due_at_once_and_its_tag_comes_back() {
    let mut scheduled = Schedule::new(8);
    scheduled.push(at(5), "peer", &[note(1)]).unwrap();
    assert_eq!(scheduled.take_due(at(1_000)).unwrap().tag, "peer");
}

#[test]
fn entries_come_out_by_time_and_those_of_one_time_in_the_order_pushed() {
    let mut scheduled = Schedule::new(8);
    scheduled.push(at(30), (), &[note(3)]).unwrap();
    scheduled.push(at(10), (), &[note(1)]).unwrap();
    scheduled.push(at(30), (), &[note(4)]).unwrap();
    scheduled.push(at(20), (), &[note(2)]).unwrap();
    let order: Vec<_> = std::iter::from_fn(|| scheduled.take_due(at(100)))
        .map(|entry| entry.packets[0])
        .collect();
    assert_eq!(order, [note(1), note(2), note(3), note(4)]);
}

#[test]
fn past_the_capacity_every_packet_of_the_call_comes_back_and_nothing_is_kept() {
    let mut scheduled = Schedule::new(3);
    scheduled.push(at(1), (), &[note(1), note(2)]).unwrap();
    let refused = scheduled
        .push(at(2), (), &[note(3), note(4)])
        .expect_err("two more do not fit in one left");
    assert_eq!(refused, [note(3), note(4)]);
    assert_eq!(scheduled.len(), 2);
    // One does fit, and the room a taken entry frees is reusable.
    scheduled.push(at(2), (), &[note(5)]).unwrap();
    assert_eq!(scheduled.len(), 3);
    scheduled.take_due(at(1)).unwrap();
    scheduled.push(at(3), (), &[note(3), note(4)]).unwrap();
    assert_eq!(scheduled.len(), 3);
}

#[test]
fn a_zero_capacity_refuses_everything_and_an_empty_call_keeps_nothing() {
    let mut scheduled = Schedule::new(0);
    assert_eq!(scheduled.push(at(1), (), &[note(1)]), Err(vec![note(1)]));
    assert_eq!(scheduled.push(at(1), (), &[]), Ok(()));
    assert_eq!(scheduled.next_due(), None);
}

/// A closing output discards what is not due and knows how many packets that was.
#[test]
fn discarding_returns_the_count_and_empties_the_schedule() {
    let mut scheduled = Schedule::new(8);
    scheduled.push(at(10), (), &[note(1), note(2)]).unwrap();
    scheduled.push(at(20), (), &[note(3)]).unwrap();
    assert_eq!(scheduled.discard(), 3);
    assert_eq!(scheduled.len(), 0);
    assert_eq!(scheduled.next_due(), None);
}

#[test]
fn the_room_is_what_the_capacity_leaves() {
    let mut scheduled = Schedule::new(3);
    assert_eq!(scheduled.room(), 3);
    scheduled.push(at(1), (), &[note(1), note(2)]).unwrap();
    assert_eq!(scheduled.room(), 1);
    scheduled.take_due(at(1)).unwrap();
    assert_eq!(scheduled.room(), 3);
}
