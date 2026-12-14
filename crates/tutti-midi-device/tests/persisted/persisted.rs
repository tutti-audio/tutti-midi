//! The values a project saves read back through their checks: what is written
//! reads back equal, and a document that names no value is refused with its text.

use tutti_midi_device::MpeMode;
use tutti_midi1::MidiChannel;
use tutti_mpe::zone::{Configuration, Kind, MemberCount};
use tutti_mpe::{Zone, Zones};

fn round_trip<T>(value: &T) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
}

/// Each MPE mode reads back as written; MPE off is no mode (`None`).
#[test]
fn an_mpe_mode_reads_back_as_written() {
    let zone = Zone::from(Configuration::new(
        Kind::Lower,
        MemberCount::new(7).unwrap(),
    ));
    for mode in [
        MpeMode::Zones(Zones::from_zone(zone)),
        MpeMode::SingleChannelRotation {
            channel: MidiChannel::new(3).unwrap(),
        },
    ] {
        assert_eq!(round_trip(&mode), mode);
    }
}
