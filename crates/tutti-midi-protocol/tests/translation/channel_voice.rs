//! `channel_voice` and `Message::to_midi2` against M2-104 Appendix D.3 and the
//! message kinds: a MIDI 1.0 channel voice message reads as the MIDI 2.0 one
//! `Message::to_midi2` gives, a MIDI 2.0 one as it came (its Note On at velocity 0 a Note
//! On, M2-104 §7.4.2), and nothing else reads as channel voice.

use tutti_midi_protocol::channel_voice;
use tutti_ump::midi1::parse_exact;
use tutti_ump::{
    Address, Attribute, ControllerNumber, Message, MessageType, MidiChannel, MidiGroup, NoteNumber,
    NoteVelocity, System, U7, Ump, Voice1, Voice2,
};

/// The MIDI 2.0 packet of the one MIDI 1.0 message at the start of `bytes`.
fn packet_of(group: MidiGroup, bytes: &[u8]) -> Option<Ump> {
    parse_exact(group, bytes)
        .and_then(|message| message.to_midi2().ok())
        .map(Ump::from)
}

fn address() -> Address {
    Address {
        group: MidiGroup::new(5).unwrap(),
        channel: MidiChannel::new(9).unwrap(),
    }
}

#[test]
fn a_midi_1_message_reads_as_midi_2() {
    let voices = [
        Voice1::NoteOn {
            note: NoteNumber::new(60).unwrap(),
            velocity: U7::new(100).unwrap(),
        },
        // M2-104 App. D.3.1: a Note Off at release velocity 0x8000.
        Voice1::NoteOn {
            note: NoteNumber::new(60).unwrap(),
            velocity: U7::new(0).unwrap(),
        },
        Voice1::ChannelPressure(U7::new(64).unwrap()),
    ];
    for voice in voices {
        let ump = Ump::from(Message::Midi1(address(), voice));
        assert_eq!(
            channel_voice(ump),
            Some((address(), Voice2::try_from(voice).unwrap()))
        );
    }
}

#[test]
fn a_midi_2_note_on_at_velocity_0_stays_a_note_on() {
    let on = Voice2::NoteOn {
        note: NoteNumber::new(60).unwrap(),
        velocity: NoteVelocity::MIN,
        attribute: Attribute::None,
    };
    let ump = Ump::from(Message::Midi2(address(), on));
    assert_eq!(channel_voice(ump), Some((address(), on)));
}

/// M2-104 §7.4.6: Bank Select, Data Entry and the RPN and NRPN selects are ignored by a MIDI 2.0
/// Protocol receiver, so a stateless read of one is no channel voice message; a `Midi2Translator`
/// makes the message the run stands for.
/// Spec: m2-104/7.4.6#1
#[test]
fn a_midi_1_control_change_a_midi_2_receiver_ignores_is_not_channel_voice() {
    for controller in [0, 6, 32, 38, 98, 99, 100, 101] {
        let ump = Ump::from(Message::Midi1(
            address(),
            Voice1::ControlChange {
                controller: ControllerNumber::new(controller).unwrap(),
                value: U7::new(5).unwrap(),
            },
        ));
        assert_eq!(channel_voice(ump), None, "CC {controller}");
    }
}

#[test]
fn the_address_is_kept() {
    let voice = Voice1::ProgramChange(U7::new(3).unwrap());
    let translated = Message::to_midi2(Message::Midi1(address(), voice));
    assert_eq!(
        translated,
        Ok(Message::Midi2(address(), Voice2::try_from(voice).unwrap()))
    );
}

#[test]
fn other_messages_are_not_channel_voice() {
    let clock = Ump::from(Message::System(MidiGroup::MIN, System::TimingClock));
    assert_eq!(channel_voice(clock), None);
    // A reserved message type (0x6): `decode` cannot frame it.
    assert_eq!(channel_voice(Ump([0x6000_0000, 0, 0, 0])), None);
}

#[test]
fn other_messages_pass_through_to_midi2() {
    let message = Message::System(
        MidiGroup::new(2).unwrap(),
        System::SongSelect(U7::new(7).unwrap()),
    );
    assert_eq!(message.to_midi2(), Ok(message));
}

/// A note-on at velocity 100 on channel 9 of group 5, padded as a plugin's
/// three-byte MIDI field is, comes out as the MIDI 2.0 packet; a velocity-0 one
/// is a Note Off at release velocity 0x8000 (App. D.3.1); a System message is
/// the System packet.
/// Spec: m2-104/d.3.1#1, m2-104/d.3.1#2
#[test]
fn bytes_become_a_midi_2_packet() {
    let group = MidiGroup::new(5).unwrap();
    let on = packet_of(group, &[0x99, 60, 100, 0]).unwrap();
    assert_eq!(
        on,
        Ump::from(Message::Midi2(
            address(),
            Voice2::try_from(Voice1::NoteOn {
                note: NoteNumber::new(60).unwrap(),
                velocity: U7::new(100).unwrap()
            })
            .unwrap()
        ))
    );
    assert_eq!(on.message_type(), MessageType::Midi2ChannelVoice);
    let off = packet_of(group, &[0x99, 60, 0]).unwrap();
    assert_eq!(off.0[0], 0x4589_3C00);
    assert_eq!(off.0[1], 0x8000_0000);
    let clock = packet_of(group, &[0xF8, 0, 0]).unwrap();
    assert_eq!(clock, Ump([0x15F8_0000, 0, 0, 0]));
}

/// A SysEx, an undefined status, a cut-short message and a data byte with its
/// top bit set are not one message.
#[test]
fn bytes_that_are_not_one_message_are_none() {
    let group = MidiGroup::new(0).unwrap();
    for bytes in [
        &[0xF0u8, 1, 2, 0xF7][..],
        &[0xF4, 0, 0],
        &[0x90, 60],
        &[0x90, 0xC0, 1],
        &[],
    ] {
        assert_eq!(packet_of(group, bytes), None, "{bytes:02x?}");
    }
}
