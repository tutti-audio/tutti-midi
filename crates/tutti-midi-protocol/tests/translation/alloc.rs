//! The translators' documented guarantee that they allocate nothing, run under
//! `assert_no_alloc` (which aborts the test on an allocation), with the packet counts the
//! spec's rules give.

use assert_no_alloc::assert_no_alloc;
use tutti_midi_protocol::{Midi1Translator, Midi2Translator};
use tutti_ump::sysex::Sysex7Packet;
use tutti_ump::{
    Address, Bank, BendValue, ControlValue, ControllerNumber, Form, Message, MidiChannel,
    MidiGroup, NoteNumber, NoteVelocity, Nrpn, Rpn, U7, Ump, Voice1, Voice2,
};

const A: Address = Address {
    group: MidiGroup::MIN,
    channel: MidiChannel::MIN,
};

fn cc(controller: ControllerNumber, value: u8) -> Ump {
    Message::midi1(
        A,
        Voice1::control_change(controller, U7::new(value).unwrap()),
    )
    .into()
}

fn note() -> NoteNumber {
    NoteNumber::new(60).unwrap()
}

/// M2-104 D.3: one packet per message that translates alone and per run that ends, none per
/// absorbed select, Data Entry, Bank Select or prefix, and none for a MIDI 2.0 Control Change the
/// Protocol ignores (section 7.4.6). Reset All Controllers drops the run it finds waiting.
/// Spec: m2-104/d.3.3#7, m2-104/d.3.4#1
#[test]
fn the_midi_2_translator_allocates_nothing() {
    let mut translator = Midi2Translator::new();
    let input = [
        // RPN 0/0, Data Entry 12 then 0: one Registered Controller on the CC 38.
        cc(ControllerNumber::RPN_MSB, 0),
        cc(ControllerNumber::RPN_LSB, 0),
        cc(ControllerNumber::DATA_ENTRY, 12),
        cc(ControllerNumber::DATA_ENTRY_LSB, 0),
        // NRPN 1/2 with a CC 6 that waits for a trigger, which Reset All Controllers is not.
        cc(ControllerNumber::NRPN_MSB, 1),
        cc(ControllerNumber::NRPN_LSB, 2),
        cc(ControllerNumber::DATA_ENTRY, 5),
        // Bank Select 1/2 rides on the Program Change.
        cc(ControllerNumber::BANK_SELECT, 1),
        cc(ControllerNumber::BANK_SELECT_LSB, 2),
        Message::midi1(A, Voice1::ProgramChange(U7::new(3).unwrap())).into(),
        // A High Resolution Velocity Prefix, then its Note On.
        cc(ControllerNumber::VELOCITY_PREFIX, 5),
        Message::midi1(A, Voice1::note_on(note(), U7::new(100).unwrap())).into(),
        // A Control Change with no state, a MIDI 2.0 message and an ignored MIDI 2.0 CC.
        cc(ControllerNumber::new(7).unwrap(), 90),
        Message::midi2(A, Voice2::note_on(note(), NoteVelocity::MAX)).into(),
        Message::midi2(
            A,
            Voice2::control_change(ControllerNumber::DATA_ENTRY, ControlValue::MIN),
        )
        .into(),
        // Reset All Controllers passes on and drops the waiting CC 6.
        cc(ControllerNumber::RESET_ALL, 0),
        // A run that only `flush` sends.
        cc(ControllerNumber::RPN_MSB, 0),
        cc(ControllerNumber::RPN_LSB, 1),
        cc(ControllerNumber::DATA_ENTRY, 9),
    ];
    let mut translated = 0;
    let mut flushed = 0;
    assert_no_alloc(|| {
        for ump in input {
            translated += usize::from(translator.translate(ump).is_some());
        }
        translator.flush(|_, _| flushed += 1);
        translator.reset_group(MidiGroup::MIN);
        translator.reset();
    });
    // The Registered Controller, the Program Change, the Note On, the CC 7, the MIDI 2.0
    // Note On and the Reset All Controllers.
    assert_eq!(translated, 6);
    assert_eq!(flushed, 1);
}

/// M2-104 D.2: a controller is the four Control Changes of D.2.3, a Program Change with a bank
/// three messages (D.2.4), a note one, and a per-note message or a System Exclusive none (D.2.8).
/// Spec: m2-104/d.2.3#1, m2-104/d.2.4#1, m2-104/d.2.8#1
#[test]
fn the_midi_1_translator_allocates_nothing() {
    let translator = Midi1Translator::new();
    let sysex = Sysex7Packet::new(Form::Complete, &[0x7E, 0x7F, 0x06, 0x01]).unwrap();
    let input: [Ump; 6] = [
        Message::midi2(
            A,
            Voice2::Registered {
                controller: Rpn::PITCH_BEND_SENSITIVITY,
                value: ControlValue::new(12 << 25),
            },
        )
        .into(),
        Message::midi2(
            A,
            Voice2::Assignable {
                controller: Nrpn::new(U7::new(1).unwrap(), U7::new(2).unwrap()),
                value: ControlValue::new(1 << 31),
            },
        )
        .into(),
        Message::midi2(
            A,
            Voice2::ProgramChange {
                program: U7::new(3).unwrap(),
                bank: Some(Bank {
                    msb: U7::new(1).unwrap(),
                    lsb: U7::new(2).unwrap(),
                }),
            },
        )
        .into(),
        Message::midi2(
            A,
            Voice2::PerNotePitchBend {
                note: note(),
                value: BendValue::CENTER,
            },
        )
        .into(),
        Message::Sysex7(A.group, sysex).into(),
        Message::midi2(A, Voice2::note_on(note(), NoteVelocity::MAX)).into(),
    ];
    let mut messages = 0;
    let mut bytes = 0;
    assert_no_alloc(|| {
        for ump in input {
            translator.translate(ump, |sent| {
                messages += 1;
                bytes += sent.as_slice().len();
            });
        }
    });
    // 4 + 4 + 3 + 0 + 0 + 1 messages; eleven of three bytes and a two-byte Program Change.
    assert_eq!((messages, bytes), (12, 35));
}
