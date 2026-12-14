use tutti_midi_device::identity::{Learned, Match, PortDirection, SavedDevice};
use tutti_midi_device::{DeviceId, DeviceInfo};
use tutti_midi1::U7;
use tutti_midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
use tutti_midi1::sysex::ManufacturerId;
use tutti_ump::stream::ProductInstanceId;

fn said() -> Learned {
    Learned::new(
        Some(IdentityReply {
            manufacturer: ManufacturerId::new([0x00, 0x00, 0x42]).unwrap(),
            family_code: [1, 0].map(|byte| U7::new(byte).unwrap()),
            family_member_code: [7, 0].map(|byte| U7::new(byte).unwrap()),
            software_revision_level: SoftwareRevisionLevel::from(
                [1, 2, 3, 4].map(|byte| U7::new(byte).unwrap()),
            ),
        }),
        Some(ProductInstanceId::new("SN-1").unwrap()),
    )
}

#[test]
fn what_a_device_said_round_trips() {
    let json = serde_json::to_string(&said()).unwrap();
    assert_eq!(serde_json::from_str::<Learned>(&json).unwrap(), said());
    let empty = serde_json::to_string(&Learned::default()).unwrap();
    assert_eq!(
        serde_json::from_str::<Learned>(&empty).unwrap(),
        Learned::default()
    );
}

/// A value the type cannot hold is refused on the way in, not carried: a
/// Product Instance Id outside printable ASCII or past 42 bytes, a
/// manufacturer id out of range, a byte past 7 bits.
#[test]
fn a_document_with_a_bad_value_is_refused() {
    let good = serde_json::to_value(said()).unwrap();
    let bad = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut value = good.clone();
        edit(&mut value);
        serde_json::from_value::<Learned>(value).is_err()
    };
    assert!(bad(&|v| v["product_instance_id"] = "caf\u{e9}".into()));
    assert!(bad(&|v| v["product_instance_id"] = "x".repeat(43).into()));
    assert!(bad(&|v| v["identity"]["family_code"][0] = 200.into()));
    assert!(bad(&|v| v["identity"]["manufacturer"] = 70_000.into()));
    assert!(!bad(&|_| {}));
}

#[test]
fn a_saved_device_round_trips_and_a_bare_info_reads_as_knowing_nothing() {
    let table_info = serde_json::json!({
        "id": { "identity": { "Alsa": { "client": "K", "port": "P" } }, "ordinal": 0 },
        "name": "K: P",
        "direction": "Input",
    });
    let info: DeviceInfo = serde_json::from_value(table_info.clone()).unwrap();
    assert_eq!(
        info.id,
        serde_json::from_value::<DeviceId>(table_info["id"].clone()).unwrap()
    );
    assert_eq!(info.direction, PortDirection::Input);

    let saved = SavedDevice::new(info, said());
    let json = serde_json::to_string(&saved).unwrap();
    let back: SavedDevice = serde_json::from_str(&json).unwrap();
    assert_eq!(back, saved);
    assert_eq!(back.confirm(&said()), Some(Match::SameUnit));

    let old = serde_json::json!({ "info": table_info });
    let old: SavedDevice = serde_json::from_value(old).unwrap();
    assert!(old.learned().is_empty());
}
