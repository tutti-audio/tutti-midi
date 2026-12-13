//! Reading what a message does to a channel allocates nothing (the crate's documented guarantee):
//! each test runs the call under test inside `rt_alloc::in_block`, which aborts the test on an
//! allocation or a free.

use crate::rt_alloc::in_block;
use tutti_midi_state::{
    ChannelEffect, ChannelState, GroupChannelIndex, StateValue, address_from_index, address_index,
};
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::controller::{ControllerNumber, Rpn};
use tutti_midi1::{MidiChannel, U7, channel_voice};
use tutti_ump::channel_voice::{BendValue, ControlValue};
use tutti_ump::{Address, MidiGroup, midi2};

/// Reading a message of either protocol as a channel effect builds no table: a value
/// controller, a mode message, Reset All Controllers and the messages that are no state.
/// Spec: m1/mode-messages-as-all-notes-off
fn of_midi1(voice: channel_voice::ChannelVoice) -> Option<ChannelEffect> {
    ChannelEffect::of(&tutti_ump::Message::midi1(MidiChannel::MIN, voice))
}

fn of_midi2(voice: midi2::ChannelVoice) -> Option<ChannelEffect> {
    ChannelEffect::of(&tutti_ump::Message::midi2(MidiChannel::MIN, voice))
}

#[test]
fn reading_a_message_as_a_channel_effect_allocates_nothing() {
    let cc1 = |n| {
        channel_voice::ChannelVoice::control_change(
            ControllerNumber::new(n).unwrap(),
            U7::new(1).unwrap(),
        )
    };
    let cc2 = |n| {
        midi2::ChannelVoice::control_change(ControllerNumber::new(n).unwrap(), ControlValue::MAX)
    };
    let key = NoteNumber::new(60).unwrap();
    let rpn = Rpn::new(U7::new(0).unwrap(), U7::new(0).unwrap());
    let mut effects = Vec::with_capacity(12);
    in_block(|| {
        for n in 0..=127 {
            let _ = of_midi1(cc1(n));
            let _ = of_midi2(cc2(n));
        }
        effects.push(of_midi1(cc1(7)));
        effects.push(of_midi1(cc1(121)));
        effects.push(of_midi1(cc1(123)));
        effects.push(of_midi2(cc2(7)));
        effects.push(of_midi2(cc2(121)));
        effects.push(of_midi2(midi2::ChannelVoice::PitchBend(BendValue::CENTER)));
        effects.push(of_midi2(midi2::ChannelVoice::Registered {
            controller: rpn,
            value: ControlValue::MIN,
        }));
        effects.push(of_midi1(channel_voice::ChannelVoice::PolyPressure {
            note: key,
            pressure: U7::new(1).unwrap(),
        }));
    });
    let bend = Some(ChannelEffect::Sets(ChannelState::Bend));
    assert_eq!(
        effects[0],
        Some(ChannelEffect::Sets(ChannelState::Controller(
            ControllerNumber::VOLUME
        )))
    );
    assert_eq!(effects[1], Some(ChannelEffect::ResetsControllers));
    assert_eq!(effects[2], Some(ChannelEffect::EndsNotes));
    assert_eq!(effects[4], Some(ChannelEffect::ResetsControllers));
    assert_eq!(effects[5], bend);
    assert_eq!(effects[7], None);
}

/// RP-015: Reset All Controllers returns exactly the listed states to their normal values, and
/// each value converts to the MIDI 2.0 message that sets it: the walk over all of them reads no
/// heap.
/// Spec: rp-015/details#1
#[test]
fn resetting_every_state_of_reset_all_controllers_allocates_nothing() {
    let mut values = Vec::with_capacity(ChannelState::RESET_ALL_CONTROLLERS.len());
    in_block(|| {
        for state in ChannelState::RESET_ALL_CONTROLLERS {
            if let Some(value) = state.reset_value() {
                values.push((value, midi2::ChannelVoice::from(value)));
            }
        }
    });
    assert_eq!(values.len(), ChannelState::RESET_ALL_CONTROLLERS.len());
    assert!(values.contains(&(
        StateValue::Bend(BendValue::CENTER),
        midi2::ChannelVoice::PitchBend(BendValue::CENTER)
    )));
}

/// An address is its position in Group then Channel order, and a lane of the table reads back as
/// its address, for all 256.
#[test]
fn indexing_every_address_allocates_nothing() {
    let mut checked = 0;
    in_block(|| {
        for group in MidiGroup::all() {
            for channel in MidiChannel::all() {
                let address = Address { group, channel };
                let index = address_index(address);
                assert_eq!(address_from_index(index), Some(address));
                checked += 1;
            }
        }
        assert_eq!(address_from_index(256), None);
        for lane in GroupChannelIndex::all() {
            let _ = lane.address();
        }
    });
    assert_eq!(checked, 256);
}
