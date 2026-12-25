use tutti_ump::Message;
use tutti_ump::midi1::{MidiChannel, channel_voice::NoteNumber};
use tutti_ump::midi2::{ChannelVoice, Velocity};

use super::*;

fn instant(micros: u64) -> Instant {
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
    scheduled.push(instant(100), (), &[note(1)]).unwrap();
    assert_eq!(scheduled.deadline(), Some(instant(100)));
    assert_eq!(scheduled.take_due(instant(99)), None);
    assert_eq!(scheduled.len(), 1);
    let entry = scheduled.take_due(instant(100)).unwrap();
    assert_eq!(entry.packets, [note(1)]);
    assert_eq!(scheduled.len(), 0);
    assert!(scheduled.is_empty());
    assert_eq!(scheduled.deadline(), None);
}

#[test]
fn a_time_already_past_is_due_at_once_and_its_tag_comes_back() {
    let mut scheduled = Schedule::new(8);
    scheduled.push(instant(5), "peer", &[note(1)]).unwrap();
    assert_eq!(scheduled.take_due(instant(1_000)).unwrap().tag, "peer");
}

#[test]
fn entries_come_out_by_time_and_those_of_one_time_in_the_order_pushed() {
    let mut scheduled = Schedule::new(8);
    scheduled.push(instant(30), (), &[note(3)]).unwrap();
    scheduled.push(instant(10), (), &[note(1)]).unwrap();
    scheduled.push(instant(30), (), &[note(4)]).unwrap();
    scheduled.push(instant(20), (), &[note(2)]).unwrap();
    let order: Vec<_> = std::iter::from_fn(|| scheduled.take_due(instant(100)))
        .map(|entry| entry.packets[0])
        .collect();
    assert_eq!(order, [note(1), note(2), note(3), note(4)]);
}

#[test]
fn past_the_capacity_every_packet_of_the_call_comes_back_and_nothing_is_kept() {
    let mut scheduled = Schedule::new(3);
    scheduled.push(instant(1), (), &[note(1), note(2)]).unwrap();
    let refused = scheduled
        .push(instant(2), (), &[note(3), note(4)])
        .expect_err("two more do not fit in one left");
    assert_eq!(refused, [note(3), note(4)]);
    assert_eq!(scheduled.len(), 2);
    // One does fit, and the room a taken entry frees is reusable.
    scheduled.push(instant(2), (), &[note(5)]).unwrap();
    assert_eq!(scheduled.len(), 3);
    scheduled.take_due(instant(1)).unwrap();
    scheduled.push(instant(3), (), &[note(3), note(4)]).unwrap();
    assert_eq!(scheduled.len(), 3);
}

#[test]
fn a_zero_capacity_refuses_everything_and_an_empty_call_keeps_nothing() {
    let mut scheduled = Schedule::new(0);
    assert_eq!(
        scheduled.push(instant(1), (), &[note(1)]),
        Err(vec![note(1)])
    );
    assert_eq!(scheduled.push(instant(1), (), &[]), Ok(()));
    assert_eq!(scheduled.deadline(), None);
}

/// A closing output clears what is not due and knows how many packets that was.
#[test]
fn clearing_returns_the_count_and_empties_the_schedule() {
    let mut scheduled = Schedule::new(8);
    scheduled
        .push(instant(10), (), &[note(1), note(2)])
        .unwrap();
    scheduled.push(instant(20), (), &[note(3)]).unwrap();
    assert_eq!(scheduled.clear(), 3);
    assert_eq!(scheduled.len(), 0);
    assert_eq!(scheduled.deadline(), None);
}

#[test]
fn the_remaining_capacity_is_what_the_capacity_leaves() {
    let mut scheduled = Schedule::new(3);
    assert_eq!(scheduled.remaining_capacity(), 3);
    scheduled.push(instant(1), (), &[note(1), note(2)]).unwrap();
    assert_eq!(scheduled.remaining_capacity(), 1);
    scheduled.take_due(instant(1)).unwrap();
    assert_eq!(scheduled.remaining_capacity(), 3);
}

/// An empty call schedules nothing and succeeds, with room left and with none.
#[test]
fn an_empty_push_schedules_nothing_and_succeeds_with_room_or_without() {
    let mut scheduled = Schedule::new(1);
    assert_eq!(scheduled.push(instant(1), (), &[]), Ok(()));
    assert_eq!((scheduled.len(), scheduled.deadline()), (0, None));
    scheduled.push(instant(2), (), &[note(1)]).unwrap();
    assert_eq!(scheduled.remaining_capacity(), 0);
    assert_eq!(scheduled.push(instant(3), (), &[]), Ok(()));
    assert_eq!(scheduled.len(), 1);
}

/// A clone holds the same entries and is taken from on its own.
#[test]
fn a_clone_holds_the_same_entries_and_is_independent() {
    let mut scheduled = Schedule::new(4);
    scheduled
        .push(instant(10), "a", &[note(1), note(2)])
        .unwrap();
    let mut copy = scheduled.clone();
    assert_eq!(copy.len(), 2);
    assert_eq!(copy.take_due(instant(10)).unwrap().tag, "a");
    assert_eq!(copy.len(), 0);
    assert_eq!(scheduled.len(), 2);
    assert_eq!(
        scheduled.take_due(instant(10)).unwrap().packets,
        [note(1), note(2)]
    );
}
