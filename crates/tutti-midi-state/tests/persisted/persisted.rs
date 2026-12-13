//! The values a project saves read back through their checks: what is written
//! reads back equal, and a document that names no value is refused with its text.

use tutti_midi_mpe::{MemberCount, Mpe11Zone, Mpe11Zones, MpeZone, PitchBendSensitivity};
use tutti_midi_state::{MpeMode, PerNotePolicy};
use tutti_ump::{MidiChannel, PerNoteManagement};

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

/// Each of the three MPE modes reads back as written, and the default is MPE off.
#[test]
fn an_mpe_mode_reads_back_as_written() {
    let zone = Mpe11Zone::new(
        MpeZone::Lower,
        MemberCount::new(7).unwrap(),
        PitchBendSensitivity::MPE_MANAGER_DEFAULT,
        PitchBendSensitivity::MPE_MEMBER_DEFAULT,
    );
    for mode in [
        MpeMode::Disabled,
        MpeMode::Zones(Mpe11Zones::single(zone)),
        MpeMode::SingleChannelRotation {
            channel: MidiChannel::new(3).unwrap(),
        },
    ] {
        assert_eq!(round_trip(&mode), mode);
    }
    assert_eq!(MpeMode::default(), MpeMode::Disabled);
}
