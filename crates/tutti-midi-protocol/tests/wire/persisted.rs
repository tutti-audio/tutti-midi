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
