//! The values a project saves read back through their checks: what is written
//! reads back equal, and a document that names no value is refused with its text.

use tutti_midi_protocol::PerNotePolicy;
use tutti_ump::PerNoteManagement;

fn round_trip<T>(value: &T) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
}

/// The policies read back as written.
#[test]
fn a_policy_reads_back_as_written() {
    for policy in [
        PerNotePolicy::WhenAttached(PerNoteManagement::Detach),
        PerNotePolicy::EveryNote(PerNoteManagement::DetachAndReset),
    ] {
        assert_eq!(round_trip(&policy), policy);
    }
}

/// **A zone has 1 to 15 member channels** (RP-053): the count type holds exactly
/// that range, and a persisted zone with another count is refused.
#[test]
fn a_member_count_keeps_the_range_contract() {
    use tutti_midi_protocol::MemberCount;
    use tutti_test_support::range_contract::{
        RangeContract, check_range_contract, check_range_serde,
    };
    let counts = RangeContract {
        new: MemberCount::new,
        get: MemberCount::get,
        valid: &[1, 7, 15],
        invalid: &[0, 16, 255],
    };
    check_range_contract(&counts);
    check_range_serde(&counts);
}
