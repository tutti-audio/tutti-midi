//! The sustain pedal of a packet, the closing packets that read back as the notes they close,
//! and the packets that are releases.

use crate::support::at;
use proptest::prelude::*;
use tutti_midi_device::HeldControllers;
use tutti_midi_device::recovery::{NoteKey, Sustain, ends_notes, is_release};
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::controller::ControllerNumber;
use tutti_midi1::{MidiChannel, U7, U14, channel_voice};
use tutti_ump::channel_voice::{BendValue, ControlValue, NoteVelocity};
use tutti_ump::stream::Protocol;
use tutti_ump::{Address, Message, Ump, midi2};

/// The pedal change of a packet, or `None` when it is none.
fn read(ump: &Ump) -> Option<Sustain> {
    Sustain::from_message(&ump.decode().ok()?)
}

proptest! {
    /// The Note Off of every key ends that key's note, and a pedal-up is a pedal change, up.
    #[test]
    fn a_note_off_decodes_to_the_off_of_its_key(lane in 0..=255u8, note in 0..128u8, m2 in any::<bool>()) {
        let address = at(lane >> 4, lane & 15);
        let key = NoteKey::new(address, NoteNumber::new(note).unwrap());
        let off = key.note_off();
        prop_assert_eq!(off.decode().unwrap().ended_note(), Some((address, key.note())));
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
        prop_assert_eq!(read(&up), Some(Sustain { protocol, address, down: false }));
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

/// MIDI 2.0 reads the pedal from the 32-bit value (down from half), and the
/// controller index as `decode` does.
#[test]
fn the_midi2_pedal_reads_index_and_value_as_decode_does() {
    let pedal = |w0: u32, w1: u32| read(&Ump::masked([w0, w1, 0, 0]));
    let sustain = |down| {
        Some(Sustain {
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

/// **The MIDI 1.0 pedal**: Controller 64 is down from 64 (the Damper Pedal's on and off halves,
/// MIDI 1.0 Detailed Specification, Control Change); a packet that is no pedal is no pedal change.
/// A Note On at velocity 0 is a note's end in MIDI 1.0 only (M2-104 D.3.1; `Message::ends`).
#[test]
fn a_midi1_pedal_is_down_from_64_and_other_messages_are_no_pedal() {
    let address = at(1, 2);
    let event = |message: Message| read(&Ump::from(message));
    let m1 = |voice| event(Message::midi1(address, voice));
    let pedal = |value| {
        m1(channel_voice::ChannelVoice::control_change(
            ControllerNumber::SUSTAIN,
            U7::new(value).unwrap(),
        ))
    };
    let sustain = |down| {
        Some(Sustain {
            protocol: Protocol::Midi1,
            address,
            down,
        })
    };
    assert_eq!(pedal(63), sustain(false));
    assert_eq!(pedal(64), sustain(true));
    let note = NoteNumber::new(60).unwrap();
    assert!(m1(channel_voice::ChannelVoice::note_on(note, U7::MIN)).is_none());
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
                        ends_notes(&control_change(protocol, address, cc)),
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
        assert!(!ends_notes(&Ump::from(packet)), "{packet:?}");
    }
}

/// A note-off and a panic controller are releases; a note-on and Mod Wheel (CC 1) are not.
#[test]
fn note_offs_and_panics_are_releases_and_note_ons_are_not() {
    let address = at(0, 0);
    let note = NoteNumber::new(60).unwrap();
    let velocity = U7::new(64).unwrap();
    assert!(is_release(&Ump::from(Message::midi1(
        address,
        channel_voice::ChannelVoice::note_off(note, velocity)
    ))));
    assert!(is_release(&NoteKey::new(address, note).note_off()));
    assert!(!is_release(&Ump::from(Message::midi1(
        address,
        channel_voice::ChannelVoice::note_on(note, velocity)
    ))));
    for protocol in [Protocol::Midi1, Protocol::Midi2] {
        assert!(is_release(&control_change(protocol, address, 123)));
        assert!(is_release(&control_change(protocol, address, 120)));
        assert!(!is_release(&control_change(protocol, address, 1)));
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
        assert!(ends_notes(&packet(n)), "CC {n}");
    }
    for n in [121, 122, 7] {
        assert!(!ends_notes(&packet(n)), "CC {n}");
    }
}

/// A Control Change of `value` (7-bit in MIDI 1.0, upper bits in MIDI 2.0) on `controller`.
fn pedal(protocol: Protocol, controller: ControllerNumber, down: bool) -> Ump {
    let address = at(1, 2);
    Ump::from(match protocol {
        Protocol::Midi1 => Message::midi1(
            address,
            channel_voice::ChannelVoice::control_change(
                controller,
                if down { U7::MAX } else { U7::MIN },
            ),
        ),
        Protocol::Midi2 => Message::midi2(
            address,
            midi2::ChannelVoice::control_change(
                controller,
                if down {
                    ControlValue::MAX
                } else {
                    ControlValue::MIN
                },
            ),
        ),
    })
}

/// A Pitch Bend at its centre or at its lowest value.
fn bend(protocol: Protocol, centred: bool) -> Ump {
    let address = at(1, 2);
    Ump::from(match protocol {
        Protocol::Midi1 => Message::midi1(
            address,
            channel_voice::ChannelVoice::PitchBend(if centred { U14::CENTER } else { U14::MIN }),
        ),
        Protocol::Midi2 => Message::midi2(
            address,
            midi2::ChannelVoice::PitchBend(if centred {
                BendValue::CENTER
            } else {
                BendValue::MIN
            }),
        ),
    })
}

/// The pedals `HeldControllers` tracks: sustain, portamento, sostenuto, soft pedal and Hold 2.
const TRACKED_PEDALS: [ControllerNumber; 5] = [
    ControllerNumber::SUSTAIN,
    ControllerNumber::PORTAMENTO_SWITCH,
    ControllerNumber::SOSTENUTO,
    ControllerNumber::SOFT_PEDAL,
    ControllerNumber::HOLD_2,
];

/// **A pedal going up is a release**: a lost pedal-up leaves the pedal held at the receiver
/// (MIDI 1.0 Detailed Specification, Control Change messages: 0 to 63 is off). The pedal going
/// down is not a release, and nor is an untracked controller such as Legato (68) set to 0.
#[test]
fn a_tracked_pedal_going_up_is_a_release_and_going_down_is_not() {
    for protocol in [Protocol::Midi1, Protocol::Midi2] {
        for controller in TRACKED_PEDALS {
            assert!(
                is_release(&pedal(protocol, controller, false)),
                "{protocol:?} {controller:?} up"
            );
            assert!(
                !is_release(&pedal(protocol, controller, true)),
                "{protocol:?} {controller:?} down"
            );
        }
        let legato = ControllerNumber::new(68).unwrap();
        assert!(
            !is_release(&pedal(protocol, legato, false)),
            "{protocol:?} legato up"
        );
    }
}

/// **A pitch bend back at its centre is a release**: a lost bend-to-centre leaves the receiver
/// bent. A bend away from the centre is not.
#[test]
fn a_pitch_bend_returning_to_centre_is_a_release_and_a_bend_away_is_not() {
    for protocol in [Protocol::Midi1, Protocol::Midi2] {
        assert!(is_release(&bend(protocol, true)), "{protocol:?} centred");
        assert!(
            !is_release(&bend(protocol, false)),
            "{protocol:?} off centre"
        );
    }
}

/// Every message `HeldControllers` sends to put a tracked control at rest is a release, so the
/// predicate covers exactly the controls the record tracks.
#[test]
fn every_release_a_held_controller_sends_is_a_release() {
    for protocol in [Protocol::Midi1, Protocol::Midi2] {
        let mut held = HeldControllers::new();
        for controller in TRACKED_PEDALS {
            held.observe(pedal(protocol, controller, true));
        }
        held.observe(bend(protocol, false));
        let releases: Vec<Ump> = held.releases().collect();
        assert_eq!(releases.len(), TRACKED_PEDALS.len() + 1, "{protocol:?}");
        for release in releases {
            assert!(is_release(&release), "{protocol:?} {release:?}");
        }
    }
}

/// **Reset All Controllers is a release**: it returns every tracked pedal and the bend of its
/// channel to rest (RP-015), so a lost one leaves them held. Local Control (122) is not.
#[test]
fn reset_all_controllers_is_a_release_in_either_protocol() {
    for protocol in [Protocol::Midi1, Protocol::Midi2] {
        assert!(
            is_release(&control_change(protocol, at(1, 2), 121)),
            "{protocol:?}"
        );
        assert!(
            !is_release(&control_change(protocol, at(1, 2), 122)),
            "{protocol:?} local control"
        );
    }
}
