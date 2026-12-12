//! The range-checked values this crate owns: `MpeChannels`, `MonoChannels` and
//! `GroupChannelIndex` keep the range contract.

use tutti_midi_protocol::{GroupChannelIndex, MonoChannels, MpeChannels};
use tutti_test_support::range_contract::{RangeContract, check_range_contract, check_range_serde};

/// An MPE Profile zone has a Manager Channel and one to fifteen Member Channels: 2 to 16
/// channels (M2-120 §2.1).
/// Spec: m2-120/2.1#1
#[test]
fn an_mpe_channel_count_keeps_the_range_contract() {
    let counts = RangeContract {
        new: MpeChannels::new,
        get: MpeChannels::get,
        valid: &[2, 3, 15, 16],
        invalid: &[0, 1, 17, 255],
    };
    check_range_contract(&counts);
    check_range_serde(&counts);
}

/// Mono Mode On carries a channel count of 0 to 16 (M2-104 §7.4.6.1).
/// Spec: m2-104/7.4.6.1#1
#[test]
fn a_mono_channel_count_keeps_the_range_contract() {
    let counts = RangeContract {
        new: MonoChannels::new,
        get: MonoChannels::get,
        valid: &[0, 1, 15, 16],
        invalid: &[17, 18, 255],
    };
    check_range_contract(&counts);
    check_range_serde(&counts);
}

/// A lane is the position in a table of 512: 256 MIDI 1.0 lanes, then 256 MIDI 2.0 ones.
#[test]
fn a_group_channel_index_keeps_the_range_contract() {
    let lanes = RangeContract {
        new: GroupChannelIndex::new,
        get: GroupChannelIndex::get,
        valid: &[0, 1, 255, 256, 511],
        invalid: &[512, 513, 1023, u16::MAX],
    };
    check_range_contract(&lanes);
    check_range_serde(&lanes);
}
