//! The range-checked value this crate owns: `GroupChannelIndex` keeps the range contract.

use tutti_midi_device::recovery::GroupChannelIndex;
use tutti_test_support::range_contract::{RangeContract, check_range_contract, check_range_serde};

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
