//! Which channel state a message sets: MIDI 1.0 Detailed Specification (Control
//! Change, Channel Mode messages), M2-104 section 7.4.

use tutti_midi_state::{ChannelEffect, ChannelMode, ChannelState, is_panic_controller};
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::controller::{ControllerNumber, Nrpn, Rpn};
use tutti_midi1::{MidiChannel, U7, U14, channel_voice};
use tutti_ump::channel_voice::{BendValue, ControlValue};
use tutti_ump::{Message, Ump, midi2};

fn of_midi1(voice: channel_voice::ChannelVoice) -> Option<ChannelEffect> {
    ChannelEffect::of(&tutti_ump::Message::midi1(MidiChannel::MIN, voice))
}

fn of_midi2(voice: midi2::ChannelVoice) -> Option<ChannelEffect> {
    ChannelEffect::of(&tutti_ump::Message::midi2(MidiChannel::MIN, voice))
}

fn cc1(n: u8) -> Option<ChannelEffect> {
    of_midi1(channel_voice::ChannelVoice::control_change(
        ControllerNumber::new(n).unwrap(),
        U7::new(1).unwrap(),
    ))
}

fn cc2(n: u8) -> Option<ChannelEffect> {
    of_midi2(midi2::ChannelVoice::control_change(
        ControllerNumber::new(n).unwrap(),
        ControlValue::new(1),
    ))
}

#[test]
fn a_value_controller_sets_its_own_state_in_both_protocols() {
    let state = ChannelState::Controller(ControllerNumber::VOLUME);
    assert_eq!(cc1(7), Some(ChannelEffect::Sets(state)));
    assert_eq!(cc2(7), Some(ChannelEffect::Sets(state)));
}

#[test]
fn the_controllers_that_are_events_set_nothing() {
    // Portamento Control, Velocity Prefix, Data Increment, Data Decrement.
    for n in [84, 88, 96, 97] {
        assert_eq!(cc1(n), None, "CC {n}");
        assert_eq!(cc2(n), None, "CC {n}");
    }
}

#[test]
fn the_commands_of_the_mode_range_are_not_values() {
    assert_eq!(cc1(120), Some(ChannelEffect::EndsNotes));
    assert_eq!(cc1(123), Some(ChannelEffect::EndsNotes));
    assert_eq!(cc1(121), Some(ChannelEffect::ResetsControllers));
    let modes = [
        (122, ChannelMode::LocalControl),
        (124, ChannelMode::Omni),
        (125, ChannelMode::Omni),
        (126, ChannelMode::MonoPoly),
        (127, ChannelMode::MonoPoly),
    ];
    for (n, mode) in modes {
        assert_eq!(cc1(n), Some(ChannelEffect::Mode(mode)), "CC {n}");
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

#[test]
fn midi2_ignores_the_controllers_it_carries_as_other_messages() {
    // Bank select, data entry and the parameter selects have their own MIDI 2.0
    // messages (M2-104 section 7.4.2).
    for n in [0, 6, 32, 38, 98, 99, 100, 101] {
        assert_eq!(cc2(n), None, "CC {n}");
        assert!(cc1(n).is_some(), "CC {n}");
    }
}

#[test]
fn program_pressure_and_bend_set_their_state_in_both_protocols() {
    use ChannelEffect::Sets;
    assert_eq!(
        of_midi1(channel_voice::ChannelVoice::ProgramChange(
            U7::new(3).unwrap()
        )),
        Some(Sets(ChannelState::Program))
    );
    assert_eq!(
        of_midi2(midi2::ChannelVoice::ProgramChange {
            program: U7::new(3).unwrap(),
            bank: None
        }),
        Some(Sets(ChannelState::Program))
    );
    assert_eq!(
        of_midi1(channel_voice::ChannelVoice::ChannelPressure(
            U7::new(3).unwrap()
        )),
        Some(Sets(ChannelState::Pressure))
    );
    assert_eq!(
        of_midi1(channel_voice::ChannelVoice::PitchBend(U14::new(3).unwrap())),
        Some(Sets(ChannelState::Bend))
    );
}

#[test]
fn a_registered_and_an_assignable_controller_are_distinct_parameters() {
    let registered = midi2::ChannelVoice::Registered {
        controller: Rpn::new(U7::new(0).unwrap(), U7::new(2).unwrap()),
        value: ControlValue::new(0),
    };
    let assignable = midi2::ChannelVoice::Assignable {
        controller: Nrpn::new(U7::new(0).unwrap(), U7::new(2).unwrap()),
        value: ControlValue::new(0),
    };
    assert_eq!(
        of_midi2(registered),
        Some(ChannelEffect::Sets(ChannelState::Registered(Rpn::new(
            U7::new(0).unwrap(),
            U7::new(2).unwrap()
        ))))
    );
    assert_eq!(
        of_midi2(assignable),
        Some(ChannelEffect::Sets(ChannelState::Assignable(Nrpn::new(
            U7::new(0).unwrap(),
            U7::new(2).unwrap()
        ))))
    );
}

#[test]
fn notes_and_polyphonic_pressure_are_not_channel_state() {
    let note = NoteNumber::new(60).unwrap();
    assert_eq!(
        of_midi1(channel_voice::ChannelVoice::note_on(
            note,
            U7::new(9).unwrap()
        )),
        None
    );
    assert_eq!(
        of_midi1(channel_voice::ChannelVoice::note_off(
            note,
            U7::new(0).unwrap()
        )),
        None
    );
    assert_eq!(
        of_midi1(channel_voice::ChannelVoice::PolyPressure {
            note,
            pressure: U7::new(1).unwrap()
        }),
        None
    );
}

#[test]
fn the_order_of_the_state_is_the_order_a_receiver_is_told_it_in() {
    let zero = U7::new(0).unwrap();
    let order = [
        ChannelState::Program,
        ChannelState::Registered(Rpn::new(zero, zero)),
        ChannelState::Registered(Rpn::new(zero, U7::new(1).unwrap())),
        ChannelState::Registered(Rpn::new(U7::new(1).unwrap(), zero)),
        ChannelState::Assignable(Nrpn::new(zero, zero)),
        ChannelState::Assignable(Nrpn::new(U7::new(1).unwrap(), zero)),
        ChannelState::Controller(ControllerNumber::MOD_WHEEL),
        ChannelState::Pressure,
        ChannelState::Bend,
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]));
}

/// RP-015 (Response to Reset All Controllers) and M2-104 Appendix B.2: Modulation
/// and Expression (with their LSBs, M1 p.12), the pedals 64 to 67, Hold 2 (RP-015's "any other
/// controllers ... set to 0", the owner's ruling), the pressure and the bend are reset; nothing
/// else is.
/// Spec: rp-015/details Expression goes to full scale, the
/// bend to the centre, the rest to 0.
#[test]
fn reset_all_controllers_resets_exactly_the_rp015_states_to_their_values() {
    for n in 0..=127 {
        let state = ChannelState::Controller(ControllerNumber::new(n).unwrap());
        let reset = [1, 11, 33, 43, 64, 65, 66, 67, 69].contains(&n);
        let value = if n == 11 {
            ControlValue::MAX
        } else {
            ControlValue::MIN
        };
        let want = reset
            .then(|| midi2::ChannelVoice::control_change(ControllerNumber::new(n).unwrap(), value));
        assert_eq!(
            state.reset_value().map(midi2::ChannelVoice::from),
            want,
            "CC {n}"
        );
        assert_eq!(
            ChannelState::RESET_ALL_CONTROLLERS.contains(&state),
            reset,
            "CC {n}"
        );
    }
    assert_eq!(
        ChannelState::Bend
            .reset_value()
            .map(midi2::ChannelVoice::from),
        Some(midi2::ChannelVoice::PitchBend(BendValue::new(0x8000_0000)))
    );
    assert_eq!(
        ChannelState::Pressure
            .reset_value()
            .map(midi2::ChannelVoice::from),
        Some(midi2::ChannelVoice::ChannelPressure(ControlValue::new(0)))
    );
    assert_eq!(ChannelState::Program.reset_value(), None);
    let zero = U7::new(0).unwrap();
    for parameter in [
        ChannelState::Registered(Rpn::new(zero, zero)),
        ChannelState::Assignable(Nrpn::new(zero, zero)),
    ] {
        assert_eq!(parameter.reset_value(), None);
    }
    assert_eq!(ChannelState::RESET_ALL_CONTROLLERS.len(), 11);
}
