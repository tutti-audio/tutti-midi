use tutti_midi_device::identity::{
    OsDevice, OsPortIdentity, PortDirection, PortHandle, Resolved, WinMmPort,
};
use tutti_midi_device::{DeviceEvent, DeviceInfo, DeviceTable, OsChange};
use tutti_ump::stream::ProductInstanceId;

fn listed(identity: OsPortIdentity, count: u64) -> (DeviceTable, Vec<DeviceInfo>) {
    let mut table = DeviceTable::default();
    let infos = (0..count)
        .map(|n| {
            let Some(DeviceEvent::Added(info)) = table.apply(OsChange::Present(OsDevice {
                handle: PortHandle::from(n),
                identity: identity.clone(),
                name: "Keys".into(),
                direction: PortDirection::Input,
            })) else {
                unreachable!("a new handle is added")
            };
            info
        })
        .collect();
    (table, infos)
}

fn round_trip(info: &DeviceInfo) -> DeviceInfo {
    serde_json::from_str(&serde_json::to_string(info).unwrap()).unwrap()
}

#[test]
fn a_device_round_trips() {
    for identity in [
        OsPortIdentity::Product(ProductInstanceId::new("abc").unwrap()),
        OsPortIdentity::CoreMidi(-7),
        OsPortIdentity::alsa("Keystep", "MIDI 1"),
        OsPortIdentity::winmm_input(WinMmPort::Named {
            name: "Keystep".into(),
            manufacturer: 0x41,
            product: 7,
        }),
        OsPortIdentity::winmm_output(WinMmPort::Interface("path".into())),
    ] {
        let (_, infos) = listed(identity, 3);
        for info in infos {
            assert_eq!(round_trip(&info), info);
        }
    }
}

#[test]
fn the_document_names_each_identity_and_the_ordinal() {
    let pinned = [
        (
            OsPortIdentity::alsa("Keystep", "MIDI 1"),
            r#"{"identity":{"Alsa":{"client":"Keystep","port":"MIDI 1"}},"ordinal":1}"#,
        ),
        (
            OsPortIdentity::winmm_input(WinMmPort::Named {
                name: "K".into(),
                manufacturer: 1,
                product: 2,
            }),
            r#"{"identity":{"WinMmInput":{"Named":{"name":"K","manufacturer":1,"product":2}}},"ordinal":1}"#,
        ),
        (
            OsPortIdentity::winmm_output(WinMmPort::Interface("p".into())),
            r#"{"identity":{"WinMmOutput":{"Interface":"p"}},"ordinal":1}"#,
        ),
        (
            OsPortIdentity::Product(ProductInstanceId::new("abc").unwrap()),
            r#"{"identity":{"Product":"abc"},"ordinal":1}"#,
        ),
        (
            OsPortIdentity::CoreMidi(-7),
            r#"{"identity":{"CoreMidi":-7},"ordinal":1}"#,
        ),
    ];
    for (identity, text) in pinned {
        let (_, infos) = listed(identity, 2);
        assert_eq!(serde_json::to_string(&infos[1].id).unwrap(), text);
    }
}

#[test]
fn the_document_names_the_direction() {
    let (_, infos) = listed(OsPortIdentity::CoreMidi(1), 1);
    assert_eq!(
        serde_json::to_string(&infos[0]).unwrap(),
        r#"{"id":{"identity":{"CoreMidi":1},"ordinal":0},"name":"Keys","direction":"Input"}"#
    );
}

/// What an app does with a saved device: read it, resolve it, and bind only an
/// exact answer.
#[test]
fn a_restored_device_binds_only_when_exact() {
    let (table, infos) = listed(OsPortIdentity::CoreMidi(1), 1);
    assert_eq!(
        table.resolve(&round_trip(&infos[0])),
        Some(Resolved::Exact(infos[0].clone()))
    );

    let (named, infos) = listed(OsPortIdentity::alsa("Keystep", "MIDI 1"), 1);
    assert_eq!(
        named.resolve(&round_trip(&infos[0])),
        Some(Resolved::SameName(infos[0].clone()))
    );

    let (twins, infos) = listed(OsPortIdentity::alsa("Keystep", "MIDI 1"), 2);
    assert!(matches!(
        twins.resolve(&round_trip(&infos[0])),
        Some(Resolved::Ambiguous(c)) if c.len() == 2
    ));
}
