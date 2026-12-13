//! The held-note and Per-Note Management state allocate nothing once built (their documented
//! guarantee): each test builds and warms up its state outside a block, then drives the call under
//! test inside `rt_alloc::in_block`, which aborts the test on an allocation or a free.

use crate::rt_alloc::in_block;
use crate::support::{at, cc1};
use tutti_midi_state::{Held, HeldControllers, NoteKey, PerNoteManager, PerNotePolicy};
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::controller::ControllerNumber;
use tutti_midi1::{U7, U14, channel_voice};
use tutti_ump::channel_voice::{BendValue, ControlValue, NoteVelocity};
use tutti_ump::midi2::PerNoteManagement;
use tutti_ump::{Address, Message, MidiGroup, Ump, midi2};

const A: Address = at(0, 0);

fn note(number: u8) -> NoteNumber {
    NoteNumber::new(number).unwrap()
}

fn note_on1(address: Address, number: u8) -> Ump {
    Message::midi1(
        address,
        channel_voice::ChannelVoice::note_on(note(number), U7::new(100).unwrap()),
    )
    .into()
}

fn note_off2(address: Address, number: u8) -> Ump {
    Message::midi2(
        address,
        midi2::ChannelVoice::note_off(note(number), NoteVelocity::MIN),
    )
    .into()
}

/// Every key and controller observed is released once: two keys (one in each protocol), the
/// sustain, portamento, Hold 2 and the off-centre bend of MIDI 1.0, and the sostenuto of MIDI 2.0
/// (Control Changes 64 to 69 of the MIDI 1.0 Detailed Specification are the switch controllers).
#[test]
fn observing_and_releasing_held_state_allocates_nothing() {
    let mut held = Held::new();
    let input: [Ump; 7] = [
        Message::midi1(
            A,
            channel_voice::ChannelVoice::note_on(note(60), U7::new(100).unwrap()),
        )
        .into(),
        Message::midi2(A, midi2::ChannelVoice::note_on(note(61), NoteVelocity::MAX)).into(),
        cc1(0, ControllerNumber::SUSTAIN, 127),
        cc1(0, ControllerNumber::PORTAMENTO_SWITCH, 127),
        cc1(0, ControllerNumber::HOLD_2, 64),
        Message::midi1(
            A,
            channel_voice::ChannelVoice::PitchBend(U14::new(0).unwrap()),
        )
        .into(),
        Message::midi2(
            A,
            midi2::ChannelVoice::control_change(ControllerNumber::SOSTENUTO, ControlValue::MAX),
        )
        .into(),
    ];
    let mut released = 0;
    in_block(|| {
        for ump in input {
            held.observe(ump);
        }
        let all = held.release(None, |_| {
            released += 1;
            true
        });
        assert_eq!(all, Ok(()));
    });
    assert_eq!(released, 7);
    assert!(held.is_empty());
}

/// A Note On starts its key and a Note Off ends it, in either protocol (a MIDI 1.0 Note On at
/// velocity 0 is a Note Off, MIDI 1.0 Detailed Specification, Note On); the keys of every
/// address and the 128 notes of one fit the table built before the block.
#[test]
fn note_on_and_off_across_every_key_allocates_nothing() {
    let mut held = Held::new();
    let silent: Ump = Message::midi1(
        A,
        channel_voice::ChannelVoice::note_on(note(0), U7::new(0).unwrap()),
    )
    .into();
    in_block(|| {
        for group in 0..16 {
            for channel in 0..16 {
                let address = at(group, channel);
                for number in [0, 60, 127] {
                    held.observe(note_on1(address, number));
                }
            }
        }
        held.observe(note_on1(A, 0));
        held.observe(silent);
        for group in 0..16 {
            for channel in 0..16 {
                let address = at(group, channel);
                for number in [0, 60, 127] {
                    held.observe(note_off2(address, number));
                }
            }
        }
    });
    assert!(held.is_empty());
}

/// Forgetting a key sends no Note Off and answers whether it was held; releasing one Group
/// takes only that Group's keys and stops at the first the receiver refuses, which stays
/// held.
#[test]
fn forgetting_keys_and_releasing_one_group_allocates_nothing() {
    let mut held = Held::new();
    let g1 = at(1, 0);
    let key = |address, number| NoteKey::new(address, note(number));
    let (mut forgot, mut forgot_again, mut taken) = (false, true, 0);
    held.observe(note_on1(A, 60));
    held.observe(note_on1(A, 61));
    held.observe(note_on1(g1, 62));
    held.observe(note_on1(g1, 63));
    in_block(|| {
        forgot = held.forget_key(key(A, 60));
        forgot_again = held.forget_key(key(A, 60));
        // Group 1's first key is taken; the second is refused.
        let refused = held.release(Some(MidiGroup::new(1).unwrap()), |_| {
            taken += 1;
            taken == 1
        });
        assert!(refused.is_err());
    });
    assert!(forgot);
    assert!(!forgot_again);
    assert_eq!(taken, 2);
    assert_eq!(
        held.keys().len(),
        2,
        "Group 0's key 61 and Group 1's key 63 stay held"
    );
}

/// RP-015: Reset All Controllers returns the pedals and the bend of its channel to normal; the
/// held set folds a message in and releases a controller in all three ways (taken at once, refused
/// and owed, then re-sent) without a table beyond the one it holds.
/// Spec: rp-015/details#1
#[test]
fn folding_and_releasing_held_controllers_allocates_nothing() {
    let mut held = HeldControllers::new();
    let mut other = HeldControllers::new();
    other.observe(cc1(3, ControllerNumber::SOFT_PEDAL, 127));
    let bend: Ump = Message::midi2(at(2, 5), midi2::ChannelVoice::PitchBend(BendValue::MIN)).into();
    let (mut sent_each, mut sent_owed) = (0, 0);
    in_block(|| {
        for channel in 0..16 {
            held.observe(cc1(channel, ControllerNumber::SUSTAIN, 127));
            held.observe(cc1(channel, ControllerNumber::HOLD_2, 127));
        }
        held.observe(bend);
        held.union_with(&other);
        // A new value of a held pedal, then Reset All Controllers on channel 1.
        held.observe(cc1(0, ControllerNumber::SUSTAIN, 100));
        held.observe(cc1(1, ControllerNumber::RESET_ALL, 0));
        // Every release is refused: all stay held and owed.
        held.release_each(|_, _| {
            sent_each += 1;
            false
        });
        let owed = held.release_owed(|_| {
            sent_owed += 1;
            true
        });
        assert_eq!(owed, Ok(()));
        let all = held.release(None, |_| true);
        assert_eq!(all, Ok(()));
        held.clear();
    });
    assert!(sent_each > 0);
    assert_eq!(sent_each, sent_owed);
    assert!(held.is_empty());
}

/// M2-104 Appendix C.2: a sender with the `WhenAttached` policy owes Per-Note Management when
/// a note begins on a key whose controllers were touched since its strike; with `EveryNote`
/// (C.3) before every note, the first included.
/// Spec: m2-104/c.2#1, m2-104/c.3#1
#[test]
fn per_note_management_allocates_nothing() {
    let detach = PerNoteManagement::Detach;
    let mut attached = PerNoteManager::new(PerNotePolicy::WhenAttached(detach));
    let mut every = PerNoteManager::new(PerNotePolicy::EveryNote(detach));
    let on = |number| midi2::ChannelVoice::note_on(note(number), NoteVelocity::MAX);
    let off = |number| midi2::ChannelVoice::note_off(note(number), NoteVelocity::MIN);
    let bend = midi2::ChannelVoice::PerNotePitchBend {
        note: note(60),
        value: BendValue::CENTER,
    };
    let (mut owed_attached, mut owed_every) = (0, 0);
    in_block(|| {
        for message in [on(60), bend, off(60), on(60)] {
            owed_attached += usize::from(attached.before(A, &message).is_some());
        }
        for message in [on(60), off(60), on(61)] {
            owed_every += usize::from(every.before(A, &message).is_some());
        }
        attached.clear();
    });
    // Only the second Note On of key 60 follows a controller.
    assert_eq!(owed_attached, 1);
    assert_eq!(owed_every, 2);
}
