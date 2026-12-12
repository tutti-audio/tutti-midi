use tutti_ump::MidiChannel;
use tutti_ump::stream::GroupSpan;

use super::super::*;
use crate::testing::{channel, profile_table};
use tutti_midi_ci::*;

#[test]
fn the_function_block_profile_id_is_7e_00_00_01_01() {
    // M2-118 Table 4.
    assert_eq!(
        ProfileId::GM2_FUNCTION_BLOCK.to_bytes(),
        [0x7E, 0x00, 0x00, 0x01, 0x01]
    );
}

#[test]
fn the_single_channel_profile_id_is_7e_20_02_01_01() {
    // M2-119 Table 4.
    assert_eq!(
        ProfileId::GM2_SINGLE_CHANNEL.to_bytes(),
        [0x7E, 0x20, 0x02, 0x01, 0x01]
    );
}

#[test]
fn the_function_block_profile_is_addressed_to_7f() {
    // M2-118 §3.3: Device ID 0x7F in every Profile Configuration message.
    assert_eq!(Gm2FunctionBlock::ADDRESS.get(), 0x7F);
}

#[test]
fn channel_10_of_each_group_starts_as_rhythm_and_the_rest_as_melody() {
    // M2-118 §3.3: Channel 10 of every Group is a Rhythm Channel.
    for n in 0..16 {
        let role = Gm2FunctionBlock::default_role(MidiChannel::new(n).unwrap());
        assert_eq!(
            role,
            if n == 9 {
                Gm2Role::Rhythm
            } else {
                Gm2Role::Melody
            },
            "channel {}",
            n + 1
        );
    }
    assert_eq!(Gm2SingleChannel::ROLE, Gm2Role::Melody);
}

// M2-118 §3.3: 16 Channels for each Group the Function Block spans, up to 256.
#[test]
fn a_function_block_gives_16_channels_for_each_group_it_spans() {
    for (groups, channels) in [(1, 16), (3, 48), (7, 112), (16, 256)] {
        assert_eq!(
            Gm2FunctionBlock::channels(GroupSpan::new(groups).unwrap()),
            channels,
            "{groups} Groups"
        );
    }
}

#[test]
fn the_function_block_profile_counts_only_when_enabled_on_the_block() {
    let on = profile_table(
        CiDeviceId::FunctionBlock,
        ProfileId::GM2_FUNCTION_BLOCK,
        true,
    );
    assert!(Gm2FunctionBlock::enabled_on(&on));
    let off = profile_table(
        CiDeviceId::FunctionBlock,
        ProfileId::GM2_FUNCTION_BLOCK,
        false,
    );
    assert!(!Gm2FunctionBlock::enabled_on(&off));
    let on_channel = profile_table(channel(0), ProfileId::GM2_FUNCTION_BLOCK, true);
    assert!(!Gm2FunctionBlock::enabled_on(&on_channel));
    let single = profile_table(
        CiDeviceId::FunctionBlock,
        ProfileId::GM2_SINGLE_CHANNEL,
        true,
    );
    assert!(!Gm2FunctionBlock::enabled_on(&single));
}

#[test]
fn the_single_channel_profile_counts_only_when_enabled_on_that_channel() {
    let on = profile_table(channel(4), ProfileId::GM2_SINGLE_CHANNEL, true);
    assert!(Gm2SingleChannel::enabled_on(
        &on,
        MidiChannel::new(4).unwrap()
    ));
    assert!(!Gm2SingleChannel::enabled_on(
        &on,
        MidiChannel::new(5).unwrap()
    ));
    let off = profile_table(channel(4), ProfileId::GM2_SINGLE_CHANNEL, false);
    assert!(!Gm2SingleChannel::enabled_on(
        &off,
        MidiChannel::new(4).unwrap()
    ));
    let block = profile_table(
        CiDeviceId::FunctionBlock,
        ProfileId::GM2_SINGLE_CHANNEL,
        true,
    );
    assert!(!Gm2SingleChannel::enabled_on(
        &block,
        MidiChannel::new(4).unwrap()
    ));
}
