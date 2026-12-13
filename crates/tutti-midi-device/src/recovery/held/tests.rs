use super::*;
use crate::recovery::NoteKey;
use crate::testing::at;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::controller::ControllerNumber;
use tutti_midi1::{MidiChannel, U7, U14, channel_voice};
use tutti_ump::channel_voice::{BendValue, ControlValue, NoteVelocity};
use tutti_ump::{Address, Message, midi2};
use tutti_units::Messages;

const G0: MidiGroup = MidiGroup::MIN;
const G1: MidiGroup = MidiGroup::new(1).unwrap();

fn on(group: MidiGroup, channel: u8, note: u8) -> Ump {
    let address = Address {
        group,
        channel: MidiChannel::new(channel).unwrap(),
    };
    Message::midi2(
        address,
        midi2::ChannelVoice::note_on(NoteNumber::new(note).unwrap(), NoteVelocity::MAX),
    )
    .into()
}

fn off(group: MidiGroup, channel: u8, note: u8) -> Ump {
    let address = Address {
        group,
        channel: MidiChannel::new(channel).unwrap(),
    };
    NoteKey::new(address, NoteNumber::new(note).unwrap()).note_off()
}

fn drain(held: &mut Held, group: Option<MidiGroup>) -> Vec<Ump> {
    let mut out = Vec::new();
    held.release(group, |u| {
        out.push(u);
        true
    })
    .unwrap();
    out
}

/// Whether nothing is held: a release that is refused its first message
/// keeps everything, so it only probes.
fn is_empty(held: &mut Held) -> bool {
    let probe = held.release(None, |_| false);
    probe.is_ok()
}

/// **A release ends exactly what was started**: two keys down and one up,
/// the release is one Note Off for the key still down; a second release has
/// nothing to send.
#[test]
fn a_release_ends_the_keys_still_down_and_only_those() {
    let mut held = Held::new();
    held.observe(on(G0, 0, 60));
    held.observe(on(G0, 0, 64));
    held.observe(Message::midi2(
        Address {
            group: G0,
            channel: MidiChannel::new(0).unwrap(),
        },
        midi2::ChannelVoice::note_off(NoteNumber::new(60).unwrap(), NoteVelocity::MIN),
    ));
    assert_eq!(drain(&mut held, None), [off(G0, 0, 64)]);
    assert!(is_empty(&mut held));
    assert!(drain(&mut held, None).is_empty());
}

/// **A MIDI 1.0 Note On at velocity 0 is an off** (MIDI 1.0 Detailed
/// Specification, Note On): the key it names is not held; the same bytes in
/// MIDI 2.0 are a note on (M2-104 section 7.4.2).
#[test]
fn a_midi1_note_on_at_velocity_zero_ends_the_key() {
    let mut held = Held::new();
    let m1_on = |v: u8| {
        Ump::from(Message::midi1(
            MidiChannel::new(2).unwrap(),
            channel_voice::ChannelVoice::note_on(NoteNumber::new(60).unwrap(), U7::new(v).unwrap()),
        ))
    };
    held.observe(m1_on(100));
    assert!(!is_empty(&mut held));
    held.observe(m1_on(0));
    assert!(is_empty(&mut held));
}

/// **A release for one Group leaves the other's alone** (a Group is a cable,
/// M2-104 section 2.1.2): notes on Groups 1 and 2, release Group 2, and
/// Group 1's note is still held.
/// Spec: m2-104/2.1.2#2
#[test]
fn a_release_for_one_group_leaves_the_others_held() {
    let mut held = Held::new();
    held.observe(on(G0, 0, 60));
    held.observe(on(G1, 0, 61));
    held.observe(Message::midi1(
        Address {
            group: G1,
            channel: MidiChannel::new(0).unwrap(),
        },
        channel_voice::ChannelVoice::control_change(
            ControllerNumber::SUSTAIN,
            U7::new(127).unwrap(),
        ),
    ));
    let sent = drain(&mut held, Some(G1));
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], off(G1, 0, 61));
    assert!(!is_empty(&mut held));
    assert_eq!(drain(&mut held, Some(G0)), [off(G0, 0, 60)]);
}

/// **A receiver with no room is asked again for what it refused**: refusing
/// the second of three keys leaves it and the third held, and the next
/// release sends exactly those.
#[test]
fn a_refused_release_stays_held_for_the_next() {
    let mut held = Held::new();
    for n in [60, 61, 62] {
        held.observe(on(G0, 0, n));
    }
    let mut taken = 0;
    let refused = held
        .release(None, |_| {
            taken += 1;
            taken < 2
        })
        .unwrap_err();
    assert_eq!(refused, ReleaseError::new(Messages::new(1)));
    assert_eq!(taken, 2);
    assert_eq!(drain(&mut held, None), [off(G0, 0, 61), off(G0, 0, 62)]);
}

/// **Notes first, then every hold pedal and the bend** (MIDI 1.0 Detailed
/// Specification Appendix A-5: a pedal that is down defeats the offs), each
/// one a message in the protocol it was sent in: Group 3 channel 6 holds a
/// key, the four pedals and an off-centre bend in MIDI 1.0 and in MIDI 2.0.
/// The release is the MIDI 2.0 Note Off, then for each protocol CC 64, 66, 67
/// and 69 at 0 (MIDI 1.0 Detailed Specification, Control Change messages:
/// Damper Pedal (Sustain), Sostenuto, Soft Pedal, Hold 2) and the bend at its
/// centre (0x2000 in MIDI 1.0, 0x80000000 in MIDI 2.0), as these words.
#[test]
fn a_release_frees_every_pedal_and_centres_the_bend_message_by_message() {
    let address = at(3, 6);
    let mut held = Held::new();
    for cc in [64, 66, 67, 69] {
        let cc = ControllerNumber::new(cc).unwrap();
        held.observe(Message::midi1(
            address,
            channel_voice::ChannelVoice::control_change(cc, U7::new(127).unwrap()),
        ));
        held.observe(Message::midi2(
            address,
            midi2::ChannelVoice::control_change(cc, ControlValue::MAX),
        ));
    }
    held.observe(Message::midi1(
        address,
        channel_voice::ChannelVoice::PitchBend(U14::new(0).unwrap()),
    ));
    held.observe(Message::midi2(
        address,
        midi2::ChannelVoice::PitchBend(BendValue::new(0)),
    ));
    held.observe(Message::midi1(
        address,
        channel_voice::ChannelVoice::note_on(NoteNumber::new(60).unwrap(), U7::new(100).unwrap()),
    ));
    let m1 = |word: u32| Ump::masked([0x2000_0000 | 0x0306_0000 | word, 0, 0, 0]);
    let m2 = |word: u32, data: u32| Ump::masked([0x4000_0000 | 0x0306_0000 | word, data, 0, 0]);
    assert_eq!(
        drain(&mut held, None),
        [
            m2(0x0080_3c00, 0),
            m1(0x00b0_4000),
            m1(0x00b0_4200),
            m1(0x00b0_4300),
            m1(0x00b0_4500),
            m1(0x00e0_0040),
            m2(0x00b0_4000, 0),
            m2(0x00b0_4200, 0),
            m2(0x00b0_4300, 0),
            m2(0x00b0_4500, 0),
            m2(0x00e0_0000, 0x8000_0000),
        ]
    );
    assert!(is_empty(&mut held));
}

/// **A pedal is held from the middle of its range** (MIDI 1.0 Detailed
/// Specification, Control Change messages: 0 to 63 off, 64 to 127 on; MIDI
/// 2.0 the upper half of 32 bits) and a bend from any value but its centre.
#[test]
fn a_controller_is_held_from_its_midpoint_and_let_go_back_at_normal() {
    let address = Address::from(MidiChannel::new(0).unwrap());
    let cc = |v: u8| {
        Message::midi1(
            address,
            channel_voice::ChannelVoice::control_change(
                ControllerNumber::SUSTAIN,
                U7::new(v).unwrap(),
            ),
        )
    };
    let cc2 = |v: u32| {
        Message::midi2(
            address,
            midi2::ChannelVoice::control_change(ControllerNumber::SUSTAIN, ControlValue::new(v)),
        )
    };
    let mut held = HeldControllers::new();
    for (message, down) in [
        (cc(63), false),
        (cc(64), true),
        (cc(0), false),
        (cc2(0x7fff_ffff), false),
        (cc2(0x8000_0000), true),
        (cc2(0), false),
    ] {
        held.observe(message.into());
        assert_eq!(!held.is_empty(), down, "{message:?}");
    }
    let bend = Message::midi1(address, channel_voice::ChannelVoice::PitchBend(U14::CENTER));
    held.observe(bend.into());
    assert!(held.is_empty());
    held.observe(
        Message::midi1(
            address,
            channel_voice::ChannelVoice::PitchBend(U14::new(0x2001).unwrap()),
        )
        .into(),
    );
    assert_eq!(held.releases().count(), 1);
    held.observe(bend.into());
    assert!(held.is_empty());
}

/// **A refused release is owed until it is paid, and a new value forgets it**:
/// three controllers held, the second refused, so it and the third are owed
/// and still held; a `release_pending` that takes one and refuses the next leaves the last
/// owed; a release the source then supersedes is no longer owed.
#[test]
fn a_refused_release_is_owed_until_paid_and_a_new_value_forgets_it() {
    let address = Address::from(MidiChannel::new(0).unwrap());
    let mut held = HeldControllers::new();
    for cc in [64, 66, 67] {
        held.observe(
            Message::midi1(
                address,
                channel_voice::ChannelVoice::control_change(
                    ControllerNumber::new(cc).unwrap(),
                    U7::new(127).unwrap(),
                ),
            )
            .into(),
        );
    }
    let mut offered = Vec::new();
    held.release_each(|_, owed| {
        offered.push(owed);
        offered.len() < 2
    });
    assert_eq!(offered, [false, false, false]);
    assert!(held.has_pending_releases());
    assert_eq!(held.releases().count(), 2);
    let mut taken = 0;
    let refused = held
        .release_pending(|_| {
            taken += 1;
            taken < 2
        })
        .unwrap_err();
    assert_eq!(refused, ReleaseError::new(Messages::new(1)));
    assert_eq!(held.releases().count(), 1);
    assert!(held.has_pending_releases());
    held.observe(
        Message::midi1(
            address,
            channel_voice::ChannelVoice::control_change(
                ControllerNumber::new(67).unwrap(),
                U7::new(0).unwrap(),
            ),
        )
        .into(),
    );
    held.release_pending(|_| unreachable!("nothing is owed now"))
        .unwrap();
    assert!(held.is_empty());
    assert!(!held.has_pending_releases());
}

/// **A key forgotten sends nothing and is no longer held**: the release after
/// it ends only the key that remains.
#[test]
fn a_forgotten_key_is_not_released() {
    let mut held = Held::new();
    held.observe(on(G0, 0, 60));
    held.observe(on(G0, 0, 61));
    let key = NoteKey::new(at(0, 0), NoteNumber::new(60).unwrap());
    assert!(held.remove(key));
    assert!(!held.remove(key));
    assert_eq!(drain(&mut held, None), [off(G0, 0, 61)]);
}

/// **A refusal reports what was taken across keys and controllers**: two keys
/// and a pedal held, the third message refused, the error says two were taken.
#[test]
fn a_release_error_counts_what_keys_and_controllers_took() {
    let mut held = Held::new();
    held.observe(on(G0, 0, 60));
    held.observe(on(G0, 0, 61));
    held.observe(Message::midi1(
        at(0, 0),
        channel_voice::ChannelVoice::control_change(
            ControllerNumber::SUSTAIN,
            U7::new(127).unwrap(),
        ),
    ));
    let mut seen = 0;
    let refused = held
        .release(None, |_| {
            seen += 1;
            seen <= 2
        })
        .unwrap_err();
    assert_eq!(refused, ReleaseError::new(Messages::new(2)));
    assert_eq!(
        refused.to_string(),
        "a release was refused after 2 were taken"
    );
    assert_eq!(held.controllers().releases().count(), 1);
    assert!(held.keys().is_empty());
}

/// **Debug prints counts**, not the tables.
#[test]
fn debug_prints_the_counts_of_what_is_held() {
    let mut held = Held::new();
    held.observe(on(G0, 0, 60));
    held.observe(Message::midi1(
        Address::from(MidiChannel::new(0).unwrap()),
        channel_voice::ChannelVoice::control_change(
            ControllerNumber::SUSTAIN,
            U7::new(127).unwrap(),
        ),
    ));
    assert_eq!(format!("{held:?}"), "Held { notes: 1, controllers: 1 }");
}
