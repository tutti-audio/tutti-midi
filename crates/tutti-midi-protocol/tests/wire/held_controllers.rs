//! The controllers a source leaves off their normal position against RP-015's Response to
//! Reset All Controllers.

use tutti_midi_protocol::HeldControllers;
use tutti_ump::{
    Address, BendValue, ControlValue, ControllerNumber, Message, MidiChannel, MidiGroup, U7, U14,
    Ump, Voice1, Voice2,
};

fn address(channel: u8) -> Address {
    Address {
        group: MidiGroup::MIN,
        channel: MidiChannel::new(channel).unwrap(),
    }
}

fn cc1(channel: u8, controller: ControllerNumber, value: u8) -> Ump {
    Message::midi1(
        address(channel),
        Voice1::control_change(controller, U7::new(value).unwrap()),
    )
    .into()
}

/// The controller numbers and values the held set hands out to bring each back.
fn closes(held: &HeldControllers) -> Vec<Message> {
    held.closes().map(|ump| ump.decode().unwrap()).collect()
}

/// RP-015: Reset All Controllers sets the pedals (64, 65, 66, 67) to 0 and the pitch bender
/// to centre ("Set Pedals (#64, #65, #66, #67) to 0", "Set pitch bender to center (64/0)"), so
/// the channel's controllers of that set are no longer off their normal position. Only that
/// channel's are, and Hold 2 (69), which RP-015 does not list, stays held.
/// Spec: rp-015/details#1
#[test]
fn reset_all_controllers_returns_the_pedals_and_the_bend_of_its_channel() {
    let mut held = HeldControllers::new();
    for controller in [
        ControllerNumber::SUSTAIN,
        ControllerNumber::PORTAMENTO_SWITCH,
        ControllerNumber::SOSTENUTO,
        ControllerNumber::SOFT_PEDAL,
        ControllerNumber::HOLD_2,
    ] {
        held.observe(cc1(0, controller, 127));
        held.observe(cc1(1, controller, 127));
    }
    held.observe(Ump::from(Message::midi1(
        address(0),
        Voice1::PitchBend(U14::new(0).unwrap()),
    )));
    assert_eq!(held.len(), 11);
    held.observe(cc1(0, ControllerNumber::RESET_ALL, 0));
    // Channel 0 keeps Hold 2; channel 1 keeps all five.
    assert_eq!(held.len(), 6);
    assert_eq!(
        closes(&held)[0],
        Message::midi1(
            address(0),
            Voice1::control_change(ControllerNumber::HOLD_2, U7::MIN)
        )
    );
    // A MIDI 2.0 Reset All Controllers does the same on its own lane.
    let mut held = HeldControllers::new();
    held.observe(Ump::from(Message::midi2(
        address(2),
        Voice2::control_change(ControllerNumber::PORTAMENTO_SWITCH, ControlValue::MAX),
    )));
    held.observe(Ump::from(Message::midi2(
        address(2),
        Voice2::PitchBend(BendValue::MIN),
    )));
    assert_eq!(held.len(), 2);
    held.observe(Ump::from(Message::midi2(
        address(2),
        Voice2::control_change(ControllerNumber::RESET_ALL, ControlValue::MIN),
    )));
    assert!(held.is_empty());
}

/// The set that closes the lane brings each pedal of RP-015's list, portamento included, to 0
/// and the bend to centre; a pedal of the MIDI 1.0 specification is on from 64.
/// Spec: rp-015/details#1
#[test]
fn every_pedal_of_the_list_is_held_from_64_and_closed_at_0() {
    for controller in [
        ControllerNumber::SUSTAIN,
        ControllerNumber::PORTAMENTO_SWITCH,
        ControllerNumber::SOSTENUTO,
        ControllerNumber::SOFT_PEDAL,
    ] {
        let mut held = HeldControllers::new();
        held.observe(cc1(0, controller, 63));
        assert!(held.is_empty(), "{controller:?} at 63 is off");
        held.observe(cc1(0, controller, 64));
        assert_eq!(
            closes(&held),
            [Message::midi1(
                address(0),
                Voice1::control_change(controller, U7::MIN)
            )]
        );
    }
}
