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
fn releases(held: &HeldControllers) -> Vec<Message> {
    held.releases().map(|ump| ump.decode().unwrap()).collect()
}

/// RP-015: Reset All Controllers sets the pedals (64, 65, 66, 67) to 0 and the pitch bender
/// to centre ("Set Pedals (#64, #65, #66, #67) to 0", "Set pitch bender to center (64/0)"), and
/// "any other controllers that a device can respond to" to 0: Hold 2 (69), a hold switch, is
/// among them. The channel's controllers are no longer off their normal position; only that
/// channel's are.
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
    // Channel 0 holds nothing; channel 1 keeps all five.
    assert_eq!(held.len(), 5);
    assert!(releases(&held).iter().all(|m| matches!(
        m,
        Message::Midi1(a, _) if *a == address(1)
    )));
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

/// RP-015's catch-all ("any other controllers ... set to 0") releases a held Hold 2 (69) on
/// Reset All Controllers, in both protocols.
/// Spec: rp-015/details#1
#[test]
fn reset_all_controllers_releases_hold_2_in_both_protocols() {
    let mut held = HeldControllers::new();
    held.observe(cc1(0, ControllerNumber::HOLD_2, 127));
    assert_eq!(held.len(), 1);
    held.observe(cc1(0, ControllerNumber::RESET_ALL, 0));
    assert!(held.is_empty());

    let mut held = HeldControllers::new();
    held.observe(Ump::from(Message::midi2(
        address(3),
        Voice2::control_change(ControllerNumber::HOLD_2, ControlValue::MAX),
    )));
    assert_eq!(held.len(), 1);
    held.observe(Ump::from(Message::midi2(
        address(3),
        Voice2::control_change(ControllerNumber::RESET_ALL, ControlValue::MIN),
    )));
    assert!(held.is_empty());
}

/// The set that releases the lane brings each pedal of RP-015's list, portamento included, to 0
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
            releases(&held),
            [Message::midi1(
                address(0),
                Voice1::control_change(controller, U7::MIN)
            )]
        );
    }
}
