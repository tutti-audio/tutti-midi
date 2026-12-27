use super::*;

fn named(name: &str, product: u16) -> WinMmPort {
    WinMmPort::Named {
        name: name.to_owned(),
        manufacturer: 0x41,
        product,
    }
}

fn listed(name: &str) -> Reported {
    Reported {
        device: named(name, 7),
        name: name.to_owned(),
        driver_name: name.to_owned(),
    }
}

fn handles_of(ids: &mut WinMmIds, direction: PortDirection, names: &[&str]) -> Vec<u64> {
    let listed: Vec<Reported> = names.iter().map(|name| listed(name)).collect();
    ports(direction, ids, &listed)
        .iter()
        .map(|port| u64::from(port.id))
        .collect()
}

/// A device that leaves the list keeps the other devices' ids, though they move up.
#[test]
fn removing_the_first_of_three_ports_keeps_the_other_two_handles() {
    let mut ids = WinMmIds::new();
    let before = handles_of(&mut ids, PortDirection::Input, &["A", "B", "C"]);
    let after = handles_of(&mut ids, PortDirection::Input, &["B", "C"]);
    assert_eq!(after, before[1..], "B and C never left");
}

/// Ports that cannot be told apart are numbered in list order, so each keeps its handle when the
/// one before goes.
#[test]
fn ports_that_cannot_be_distinguished_are_numbered_in_list_order() {
    let mut ids = WinMmIds::new();
    let twins = handles_of(&mut ids, PortDirection::Output, &["Twin", "Twin", "Other"]);
    assert_eq!(twins.len(), 3);
    assert_ne!(twins[0], twins[1]);
    assert_ne!(twins[1], twins[2]);
    let after = handles_of(&mut ids, PortDirection::Output, &["Twin", "Other"]);
    assert_eq!(
        after,
        [twins[0], twins[2]],
        "the first twin stays the first"
    );
}

/// A device that goes away and comes back has its handle again, and no handle is ever two
/// devices'.
#[test]
fn a_device_that_comes_back_has_its_handle_and_handles_are_never_shared() {
    let mut ids = WinMmIds::new();
    let first = handles_of(&mut ids, PortDirection::Input, &["A", "B"]);
    handles_of(&mut ids, PortDirection::Input, &["B"]);
    let back = handles_of(&mut ids, PortDirection::Input, &["B", "A", "C"]);
    assert_eq!(back[..2], [first[1], first[0]]);
    assert!(!first.contains(&back[2]), "a new device has a new handle");
}

/// The input and the output of one unit have different identities and ids.
#[test]
fn the_input_and_the_output_of_one_unit_have_different_identities_and_handles() {
    let mut ids = WinMmIds::new();
    let one = [listed("USB MIDI")];
    let input = ports(PortDirection::Input, &mut ids, &one).remove(0);
    let output = ports(PortDirection::Output, &mut ids, &one).remove(0);
    assert_ne!(input.id, output.id);
    assert_ne!(input.identity, output.identity);
    assert_eq!(
        input.identity,
        OsPortIdentity::winmm_input(named("USB MIDI", 7))
    );
    assert_eq!(
        output.identity,
        OsPortIdentity::winmm_output(named("USB MIDI", 7))
    );
}

/// A device interface path names the device whatever its position or its name.
#[test]
fn an_interface_path_names_the_device_whatever_its_position_or_name() {
    let path = |path: &str, name: &str| Reported {
        device: WinMmPort::Interface(path.to_owned()),
        name: name.to_owned(),
        driver_name: name.to_owned(),
    };
    let mut ids = WinMmIds::new();
    let first = ports(
        PortDirection::Input,
        &mut ids,
        &[path("usb#vid_1", "Keystep"), path("usb#vid_2", "Pad")],
    );
    let later = ports(
        PortDirection::Input,
        &mut ids,
        &[
            path("usb#vid_2", "Pad MIDI"),
            path("usb#vid_1", "Keystep Pro"),
        ],
    );
    assert_eq!(later[0].id, first[1].id);
    assert_eq!(later[1].id, first[0].id);
}

/// A port is MIDI 1.0 with no Endpoint of its own, named apart from the ports of its device, and in
/// the direction it was listed in.
#[test]
fn a_byte_port_is_midi1_with_no_endpoint_in_list_order() {
    let mut ids = WinMmIds::new();
    let listed = [
        Reported {
            device: named("Pad", 7),
            name: "Pad (USB)".to_owned(),
            driver_name: "Pad".to_owned(),
        },
        Reported {
            device: named("Pad", 7),
            name: "Pad (USB)".to_owned(),
            driver_name: "MIDIIN2 (Pad)".to_owned(),
        },
    ];
    let list = ports(PortDirection::Input, &mut ids, &listed);
    let shape: Vec<_> = list
        .iter()
        .map(|port| {
            (
                port.name.as_str(),
                port.direction,
                (port.protocols, port.protocol),
                port.endpoint.is_none(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            (
                "Pad",
                PortDirection::Input,
                (Some(Protocols::Midi1), Some(Protocol::Midi1)),
                true,
            ),
            (
                "MIDIIN2 (Pad)",
                PortDirection::Input,
                (Some(Protocols::Midi1), Some(Protocol::Midi1)),
                true,
            ),
        ]
    );
}
