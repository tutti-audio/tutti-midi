//! The held-key event of a packet, and the closing packets that read back as the
//! events they close.

use crate::support::at;
use proptest::prelude::*;
use tutti_midi_state::{
    NoteKey, NoteKeyEvent, address_from_index, address_index, is_panic_controller, must_arrive,
};
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::controller::ControllerNumber;
use tutti_midi1::{MidiChannel, U7, channel_voice};
use tutti_ump::channel_voice::{ControlValue, NoteVelocity};
use tutti_ump::stream::Protocol;
use tutti_ump::{Address, Message, Ump, midi2};

/// The key event of a packet, or `None` when it decodes to none.
fn read(ump: &Ump) -> Option<NoteKeyEvent> {
    NoteKeyEvent::of(&ump.decode().ok()?)
}

proptest! {
    /// The Note Off of every key is an off of that key, and
    /// a pedal-up is a pedal event, up.
    #[test]
    fn a_note_off_decodes_to_the_off_of_its_key(lane in 0..256usize, note in 0..128u8, m2 in any::<bool>()) {
        let address = address_from_index(lane).unwrap();
        let key = NoteKey::new(address, NoteNumber::new(note).unwrap());
        let off = key.note_off();
        prop_assert_eq!(read(&off), Some(NoteKeyEvent::Off(key)));
        prop_assert!(off.is_note_off());
        prop_assert!(off.decode().is_ok());
        let protocol = if m2 { Protocol::Midi2 } else { Protocol::Midi1 };
        let up = Ump::from(match protocol {
            Protocol::Midi2 => Message::midi2(
                address,
                midi2::ChannelVoice::control_change(ControllerNumber::SUSTAIN, ControlValue::MIN),
            ),
            Protocol::Midi1 => Message::midi1(
                address,
                channel_voice::ChannelVoice::control_change(ControllerNumber::SUSTAIN, U7::MIN),
            ),
        });
        prop_assert_eq!(read(&up), Some(NoteKeyEvent::Sustain { protocol, address, down: false }));
        prop_assert!(up.decode().is_ok());
    }
}

#[test]
fn a_key_carries_its_fields() {
    let address = at(1, 0xf);
    let key = NoteKey::new(address, NoteNumber::new(0x45).unwrap());
    assert_eq!(
        (key.address(), key.note()),
        (address, NoteNumber::new(0x45).unwrap())
    );
}

/// A table index is group * 16 + channel, and `from_index` inverts it for
/// exactly the 256 addresses there are.
#[test]
fn an_address_index_is_group_times_sixteen_plus_channel() {
    for i in 0..300usize {
        match address_from_index(i) {
            Some(a) => {
                assert!(i < 256);
                assert_eq!(address_index(a), i);
                assert_eq!((a.group.index(), a.channel.index()), (i / 16, i % 16));
            }
            None => assert!(i >= 256),
        }
    }
}

/// MIDI 2.0 reads the pedal from the 32-bit value (down from half), and the
/// controller index as `decode` does.
#[test]
fn the_midi2_pedal_reads_index_and_value_as_decode_does() {
    let pedal = |w0: u32, w1: u32| read(&Ump::masked([w0, w1, 0, 0]));
    let sustain = |down| {
        Some(NoteKeyEvent::Sustain {
            protocol: Protocol::Midi2,
            address: at(3, 3),
            down,
        })
    };
    assert_eq!(pedal(0x43b3_4000, 0x8000_0000), sustain(true));
    assert_eq!(pedal(0x43b3_4000, 0x7fff_ffff), sustain(false));
    assert_eq!(pedal(0x43b3_4000, 0), sustain(false));
    // Controller 65 is not the pedal.
    assert!(pedal(0x43b3_4100, 0xffff_ffff).is_none());
}

/// **M2-104 D.3.1 and the MIDI 1.0 pedal**: a MIDI 1.0 Note On at velocity 0 is an
/// off and a MIDI 2.0 one an on; a MIDI 1.0 pedal is down from 64; a packet that
/// is no note or pedal is no key event.
#[test]
fn a_note_on_at_velocity_zero_is_an_off_in_midi1_only_and_a_pedal_is_down_from_64() {
    let address = at(1, 2);
    let key = NoteKey::new(address, NoteNumber::new(60).unwrap());
    let event = |message: Message| read(&Ump::from(message));
    let m1 = |voice| event(Message::midi1(address, voice));
    let note = NoteNumber::new(60).unwrap();
    assert_eq!(
        m1(channel_voice::ChannelVoice::note_on(note, U7::MIN)),
        Some(NoteKeyEvent::Off(key))
    );
    assert_eq!(
        m1(channel_voice::ChannelVoice::note_on(
            note,
            U7::new(1).unwrap()
        )),
        Some(NoteKeyEvent::On(key))
    );
    assert_eq!(
        event(Message::midi2(
            address,
            midi2::ChannelVoice::note_on(note, NoteVelocity::MIN)
        )),
        Some(NoteKeyEvent::On(key))
    );
    let pedal = |value| {
        m1(channel_voice::ChannelVoice::control_change(
            ControllerNumber::SUSTAIN,
            U7::new(value).unwrap(),
        ))
    };
    let sustain = |down| {
        Some(NoteKeyEvent::Sustain {
            protocol: Protocol::Midi1,
            address,
            down,
        })
    };
    assert_eq!(pedal(63), sustain(false));
    assert_eq!(pedal(64), sustain(true));
    assert!(
        m1(channel_voice::ChannelVoice::PitchBend(
            tutti_midi1::U14::CENTER
        ))
        .is_none()
    );
    assert!(
        event(Message::System(
            address.group,
            tutti_midi1::system::System::RealTime(tutti_midi1::system::RealTime::Start)
        ))
        .is_none()
    );
}

fn control_change(protocol: Protocol, address: Address, controller: u8) -> Ump {
    let controller = ControllerNumber::new(controller).unwrap();
    Ump::from(match protocol {
        Protocol::Midi1 => Message::midi1(
            address,
            channel_voice::ChannelVoice::control_change(controller, U7::new(5).unwrap()),
        ),
        Protocol::Midi2 => Message::midi2(
            address,
            midi2::ChannelVoice::control_change(controller, ControlValue::new(5 << 25)),
        ),
    })
}

/// **The channel-mode controllers that end every sounding note are panics**
/// (MIDI 1.0 Detailed Specification, Channel Mode Messages: All Sound Off silences every
/// note; "Messages 123 through 127 also function as All Notes Off"): All Sound Off (120), All Notes Off (123) and the mode
/// switches 124 to 127, in either protocol, on any channel and group. Reset All
/// Controllers (121), Local Control (122) and every other controller are not, nor
/// is any other message with the same data byte.
#[test]
fn panic_controllers_are_120_and_123_to_127_in_either_protocol() {
    for protocol in [Protocol::Midi1, Protocol::Midi2] {
        for group in [0, 7, 15] {
            for channel in [0, 3, 15] {
                let address = at(group, channel);
                for cc in 0..=127 {
                    assert_eq!(
                        is_panic_controller(&control_change(protocol, address, cc)),
                        matches!(cc, 120 | 123..=127),
                        "{protocol:?} CC {cc}"
                    );
                }
            }
        }
    }
    let address = at(0, 0);
    let key = |n: u8| NoteNumber::new(n).unwrap();
    let packets = [
        Message::midi1(
            address,
            channel_voice::ChannelVoice::note_on(key(120), U7::new(64).unwrap()),
        ),
        Message::midi1(
            address,
            channel_voice::ChannelVoice::note_off(key(123), U7::new(64).unwrap()),
        ),
        Message::midi2(
            address,
            midi2::ChannelVoice::note_on(key(120), NoteVelocity::MIN),
        ),
        Message::System(
            address.group,
            tutti_midi1::system::System::RealTime(tutti_midi1::system::RealTime::Start),
        ),
    ];
    for packet in packets {
        assert!(!is_panic_controller(&Ump::from(packet)), "{packet:?}");
    }
}

/// What must arrive is a note-off or a panic controller, and nothing else: a
/// note-on and Mod Wheel (CC 1) may be lost.
#[test]
fn only_note_offs_and_panics_must_arrive() {
    let address = at(0, 0);
    let note = NoteNumber::new(60).unwrap();
    let velocity = U7::new(64).unwrap();
    assert!(must_arrive(&Ump::from(Message::midi1(
        address,
        channel_voice::ChannelVoice::note_off(note, velocity)
    ))));
    assert!(must_arrive(&NoteKey::new(address, note).note_off()));
    assert!(!must_arrive(&Ump::from(Message::midi1(
        address,
        channel_voice::ChannelVoice::note_on(note, velocity)
    ))));
    for protocol in [Protocol::Midi1, Protocol::Midi2] {
        assert!(must_arrive(&control_change(protocol, address, 123)));
        assert!(must_arrive(&control_change(protocol, address, 120)));
        assert!(!must_arrive(&control_change(protocol, address, 1)));
    }
}

/// A queue must keep the messages that end notes: All Sound Off, All Notes Off and the Omni,
/// Mono and Poly modes (M1 Mode Messages as All Notes Off Messages), not Reset All Controllers
/// or Local Control.
/// Spec: m1/mode-messages-as-all-notes-off
#[test]
fn all_notes_off_and_omni_mono_poly_are_panics_and_local_control_is_not() {
    let packet = |n: u8| {
        Ump::from(Message::midi1(
            MidiChannel::MIN,
            channel_voice::ChannelVoice::control_change(ControllerNumber::new(n).unwrap(), U7::MIN),
        ))
    };
    for n in [120, 123, 124, 125, 126, 127] {
        assert!(is_panic_controller(&packet(n)), "CC {n}");
    }
    for n in [121, 122, 7] {
        assert!(!is_panic_controller(&packet(n)), "CC {n}");
    }
}
