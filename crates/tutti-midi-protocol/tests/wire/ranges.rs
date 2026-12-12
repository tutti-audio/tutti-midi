//! The range-checked values and constants this crate owns: `MpeChannels`, `MonoChannels` and
//! `GroupChannelIndex` keep the range contract, and the Universal System Exclusive ids are M1's.

use tutti_midi_protocol::{
    GroupChannelIndex, IDENTITY_REQUEST, MonoChannels, MpeChannels, UNIVERSAL_NON_REAL_TIME,
    UNIVERSAL_REAL_TIME,
};
use tutti_test_support::range_contract::{RangeContract, check_range_contract, check_range_serde};
use tutti_ump::sysex::Sysex7Message;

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

/// M1 p.34: the Universal System Exclusive ids are `7E` (Non-Real Time) and `7F`
/// (Real Time), and M1 p.40's Identity Request to every device is
/// `F0 7E 7F 06 01 F7`.
#[test]
fn the_universal_ids_and_the_identity_request_are_m1s() {
    assert_eq!(UNIVERSAL_NON_REAL_TIME, 0x7E);
    assert_eq!(UNIVERSAL_REAL_TIME, 0x7F);
    let framed = [0xF0, 0x7E, 0x7F, 0x06, 0x01, 0xF7];
    let request = Sysex7Message::try_from(&framed[..]).unwrap();
    assert_eq!(request.payload().bytes(), IDENTITY_REQUEST);
}
