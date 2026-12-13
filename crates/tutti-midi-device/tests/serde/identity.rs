//! What an application declares of itself reads back as it was, through the checks of its
//! parts.

use serde_json::json;
use tutti_midi_device::MidiIdentity;
use tutti_midi1::U7;
use tutti_midi1::identity::{DeviceIdentity, SoftwareRevision};
use tutti_midi1::sysex::ManufacturerId;
use tutti_ump::stream::{EndpointName, ProductInstanceId};

fn identity() -> MidiIdentity {
    let u = |byte| U7::new(byte).unwrap();
    MidiIdentity {
        device: DeviceIdentity {
            manufacturer: ManufacturerId::new([0x00, 0x00, 0x42]).unwrap(),
            family: [u(1), u(0)],
            model: [u(7), u(0)],
            revision: SoftwareRevision::from([u(1), u(2), u(3), u(4)]),
        },
        name: "Stage piano".parse::<EndpointName>().unwrap(),
        instance: Some("SN-0001".parse::<ProductInstanceId>().unwrap()),
    }
}

#[test]
fn an_identity_reads_back_as_the_identity_it_was() {
    let identity = identity();
    let value = serde_json::to_value(identity).unwrap();
    assert_eq!(value["name"], json!("Stage piano"));
    assert_eq!(
        serde_json::from_value::<MidiIdentity>(value).unwrap(),
        identity
    );
}

#[test]
fn an_identity_whose_name_is_not_a_name_is_refused() {
    let mut value = serde_json::to_value(identity()).unwrap();
    value["name"] = json!("a".repeat(99));
    assert!(serde_json::from_value::<MidiIdentity>(value).is_err());
}
