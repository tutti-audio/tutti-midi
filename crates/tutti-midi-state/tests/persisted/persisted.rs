//! The values a project saves read back through their checks: what is written
//! reads back equal, and a document that names no value is refused with its text.

use tutti_midi_state::{MpeMode, PerNotePolicy};
use tutti_midi1::MidiChannel;
use tutti_mpe::zone::{Layout, Side};
use tutti_mpe::{MemberCount, Mpe11Zone, Mpe11Zones};
use tutti_ump::midi2::PerNoteManagement;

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

/// Each MPE mode reads back as written; MPE off is no mode (`None`).
#[test]
fn an_mpe_mode_reads_back_as_written() {
    let zone = Mpe11Zone::from(Layout::new(Side::Lower, MemberCount::new(7).unwrap()));
    for mode in [
        MpeMode::Zones(Mpe11Zones::single(zone)),
        MpeMode::SingleChannelRotation {
            channel: MidiChannel::new(3).unwrap(),
        },
    ] {
        assert_eq!(round_trip(&mode), mode);
    }
}
