//! The held-note and Per-Note Management state allocate nothing once built (their documented
//! guarantee), run under `assert_no_alloc`, which aborts the test on an allocation.

use assert_no_alloc::assert_no_alloc;
use tutti_midi_protocol::{Held, PerNoteManager, PerNotePolicy};
use tutti_ump::{
    Address, BendValue, ControlValue, ControllerNumber, Message, MidiChannel, MidiGroup,
    NoteNumber, NoteVelocity, PerNoteManagement, U7, U14, Ump, Voice1, Voice2,
};

const A: Address = Address {
    group: MidiGroup::MIN,
    channel: MidiChannel::MIN,
};

fn note(number: u8) -> NoteNumber {
    NoteNumber::new(number).unwrap()
}

fn cc1(controller: ControllerNumber, value: u8) -> Ump {
    Message::midi1(
        A,
        Voice1::control_change(controller, U7::new(value).unwrap()),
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
        Message::midi1(A, Voice1::note_on(note(60), U7::new(100).unwrap())).into(),
        Message::midi2(A, Voice2::note_on(note(61), NoteVelocity::MAX)).into(),
        cc1(ControllerNumber::SUSTAIN, 127),
        cc1(ControllerNumber::PORTAMENTO_SWITCH, 127),
        cc1(ControllerNumber::HOLD_2, 64),
        Message::midi1(A, Voice1::PitchBend(U14::new(0).unwrap())).into(),
        Message::midi2(
            A,
            Voice2::control_change(ControllerNumber::SOSTENUTO, ControlValue::MAX),
        )
        .into(),
    ];
    let mut released = 0;
    assert_no_alloc(|| {
        for ump in input {
            held.observe(ump);
        }
        let all = held.release(None, |_| {
            released += 1;
            true
        });
        assert!(all);
    });
    assert_eq!(released, 7);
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
    let on = |number| Voice2::note_on(note(number), NoteVelocity::MAX);
    let off = |number| Voice2::note_off(note(number), NoteVelocity::MIN);
    let bend = Voice2::PerNotePitchBend {
        note: note(60),
        value: BendValue::CENTER,
    };
    let (mut owed_attached, mut owed_every) = (0, 0);
    assert_no_alloc(|| {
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

/// Reading and writing the Show Control (a two-phase commit message with its checksum included), Sample Dump, Notation, MTC cueing, File Dump and MTC User Bits messages allocates
/// nothing: a payload is inline and a parse builds values on the stack.
#[test]
fn universal_capability_messages_read_and_write_allocating_nothing() {
    use tutti_midi_protocol::{Addressed, Recipient, UniversalRead, read};
    use tutti_ump::sysex::Sysex7Message;

    let inputs: [&[u8]; 9] = [
        &[
            0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x01, 0x32, 0x2E, 0x31, 0x00, 0x33, 0xF7,
        ],
        &[0xF0, 0x7E, 0x7F, 0x05, 0x04, 0x01, 0x00, 0xF7],
        &[
            0xF0, 0x7F, 0x7F, 0x03, 0x02, 0x04, 0x06, 0x03, 0x24, 0x08, 0xF7,
        ],
        &[
            0xF0, 0x7E, 0x7F, 0x04, 0x07, 0x2A, 0x3B, 0x1E, 0x18, 0x63, 0x2C, 0x02, 0x01, 0x09,
            0xF7,
        ],
        &[0xF0, 0x7F, 0x7F, 0x05, 0x00, 0x04, 0x00, 0xF7],
        // An ABORT of status `80 24` for sequence 7: checksum `10 66` by MSC section 6.5.
        &[
            0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x26, 0x10, 0x66, 0x09, 0x40, 0x07, 0x00, 0xF7,
        ],
        // A File Dump data packet of `81 02 FF`.
        &[
            0xF0, 0x7E, 0x7F, 0x07, 0x02, 0x00, 0x03, 0x50, 0x01, 0x02, 0x7F, 0x2B, 0xF7,
        ],
        &[
            0xF0, 0x7E, 0x7F, 0x07, 0x03, 0x02, 0x54, 0x45, 0x58, 0x54, 0x61, 0xF7,
        ],
        &[
            0xF0, 0x7F, 0x7F, 0x01, 0x02, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x03,
            0xF7,
        ],
    ];
    let messages: Vec<Sysex7Message> = inputs
        .iter()
        .map(|bytes| Sysex7Message::try_from(*bytes).unwrap())
        .collect();
    let mut written = 0;
    assert_no_alloc(|| {
        for message in &messages {
            let UniversalRead::Universal(Addressed {
                destination,
                message,
            }) = read(*message)
            else {
                panic!("read");
            };
            let payload = Addressed {
                destination,
                message,
            }
            .payload();
            written += payload.iter().count();
            assert_eq!(destination, Recipient::AllCall);
        }
    });
    assert!(written > 0);
}
