//! The range-checked values this crate owns keep the range contract.

use tutti_midi_mpe::{MemberCount, MpeChannels};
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
/// **A zone has 1 to 15 member channels** (RP-053): the count type holds exactly
/// that range, and a persisted zone with another count is refused.
#[test]
fn a_member_count_keeps_the_range_contract() {
    let counts = RangeContract {
        new: MemberCount::new,
        get: MemberCount::get,
        valid: &[1, 7, 15],
        invalid: &[0, 16, 255],
    };
    check_range_contract(&counts);
    check_range_serde(&counts);
}
