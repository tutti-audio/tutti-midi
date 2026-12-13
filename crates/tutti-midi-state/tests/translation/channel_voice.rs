//! `channel_voice` and the stateless conversions against M2-104 Appendix D.3 and the
//! message kinds: a MIDI 1.0 channel voice message reads as the MIDI 2.0 one it
//! converts to (M2-115), a MIDI 2.0 one as it came (its Note On at velocity 0 a Note
//! On, M2-104 §7.4.2), and nothing else reads as channel voice.

use tutti_midi_state::channel_voice;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::controller::ControllerNumber;
use tutti_midi1::system::System;
use tutti_midi1::{MidiChannel, U7, channel_voice};
use tutti_ump::channel_voice::NoteVelocity;
use tutti_ump::midi2::Attribute;
use tutti_ump::{Address, Message, MidiGroup, Ump, midi2};

fn address() -> Address {
    Address {
        group: MidiGroup::new(5).unwrap(),
        channel: MidiChannel::new(9).unwrap(),
    }
}

/// M2-115 section 4.1 scales a 7-bit velocity to 16 bits (100 is 0xC924, the repeat rule) and a
/// 7-bit pressure to 32 bits (the centre 64 is 0x8000_0000); M2-104 App. D.3.1 makes a Note On at
/// velocity 0 a Note Off at release velocity 0x8000.
/// Spec: m2-115/4.1#1, m2-104/d.3.1#1
#[test]
fn a_midi_1_message_reads_as_midi_2() {
    let cases = [
        (
            channel_voice::ChannelVoice::NoteOn {
                note: NoteNumber::new(60).unwrap(),
                velocity: U7::new(100).unwrap(),
            },
            Ump::masked([0x4599_3C00, 0xC924_0000, 0, 0]),
        ),
        (
            channel_voice::ChannelVoice::NoteOn {
                note: NoteNumber::new(60).unwrap(),
                velocity: U7::new(0).unwrap(),
            },
            Ump::masked([0x4589_3C00, 0x8000_0000, 0, 0]),
        ),
        (
            channel_voice::ChannelVoice::ChannelPressure(U7::new(64).unwrap()),
            Ump::masked([0x45D9_0000, 0x8000_0000, 0, 0]),
        ),
    ];
    for (voice, expected) in cases {
        let ump = Ump::from(Message::Midi1ChannelVoice(address(), voice));
        let (read, midi2) = channel_voice(ump).expect("a channel voice message");
        assert_eq!(read, address());
        assert_eq!(Ump::from(Message::Midi2ChannelVoice(read, midi2)), expected);
    }
}

#[test]
fn a_midi_2_note_on_at_velocity_0_stays_a_note_on() {
    let on = midi2::ChannelVoice::NoteOn {
        note: NoteNumber::new(60).unwrap(),
        velocity: NoteVelocity::MIN,
        attribute: Attribute::None,
    };
    let ump = Ump::from(Message::Midi2ChannelVoice(address(), on));
    assert_eq!(channel_voice(ump), Some((address(), on)));
}

/// M2-104 §7.4.6: Bank Select, Data Entry and the RPN and NRPN selects are ignored by a MIDI 2.0
/// Protocol receiver, so a stateless read of one is no channel voice message; a `tutti_ump::byte_stream::Translator`
/// makes the message the run stands for.
/// Spec: m2-104/7.4.6#1
#[test]
fn a_midi_1_control_change_a_midi_2_receiver_ignores_is_not_channel_voice() {
    for controller in [0, 6, 32, 38, 98, 99, 100, 101] {
        let ump = Ump::from(Message::Midi1ChannelVoice(
            address(),
            channel_voice::ChannelVoice::ControlChange {
                controller: ControllerNumber::new(controller).unwrap(),
                value: U7::new(5).unwrap(),
            },
        ));
        assert_eq!(channel_voice(ump), None, "CC {controller}");
    }
}

#[test]
fn other_messages_are_not_channel_voice() {
    let clock = Ump::from(Message::System(
        MidiGroup::MIN,
        System::RealTime(tutti_midi1::system::RealTime::TimingClock),
    ));
    assert_eq!(channel_voice(clock), None);
    // A reserved message type (0x6): `decode` cannot frame it.
    assert_eq!(channel_voice(Ump::masked([0x6000_0000, 0, 0, 0])), None);
}
