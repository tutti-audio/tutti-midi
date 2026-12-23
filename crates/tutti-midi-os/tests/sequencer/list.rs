//! Listing and announcements: what the kernel's clients and ports come to as `Port`s and `Event`s.

use tutti_alsa::{Address, Client as Peer, MidiVersion, PortCaps};
use tutti_midi_os::tutti_ump::discovery::Protocols;
use tutti_midi_os::tutti_ump::reserved::MaybeReserved;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::{Event, OsPortIdentity, PortDirection};

use crate::support::{Device, Rig, duplex, endpoint_named, sink, source, unique};

/// A peer's port is listed with the name `aconnect -l` shows, its identity, its direction and, for a
/// client with no UMP Endpoint record, the protocol it declared.
#[test]
fn a_peers_port_is_listed_with_its_name_identity_and_protocol() {
    let _slot = crate::support::slot();
    let rig = Rig::open("list");
    let device = Device::ump("device", MidiVersion::Midi2, duplex());
    let port = rig.listed(&device.listed_as());
    assert_eq!(
        port.identity,
        OsPortIdentity::alsa(device.name.as_str(), "port")
    );
    assert_eq!(port.direction, PortDirection::Bidirectional);
    assert_eq!(port.protocol, Some(Protocol::Midi2));
    assert_eq!(port.protocols, Some(Protocols::Midi2));
    assert_eq!(port.endpoint, None);
    for peer in [
        Device::ump("midi1", MidiVersion::Midi1, duplex()),
        Device::legacy("legacy", duplex()),
    ] {
        let port = rig.listed(&peer.listed_as());
        assert_eq!(port.protocol, Some(Protocol::Midi1), "{}", port.name);
    }
    assert_eq!(u64::from(port.id), u64::from(device.address()));
    // The list and the events are one reading: the port the list has, the events reported.
    assert!(rig.client.ports().contains(&port));
    rig.wait_for_event(|event| match event {
        Event::Present(listed) if listed.id == port.id => Some(()),
        _ => None,
    });
}

/// A port whose name starts with its client's is not prefixed again.
#[test]
fn a_port_named_for_its_client_is_listed_under_its_own_name() {
    let _slot = crate::support::slot();
    let rig = Rig::open("list");
    let name = unique("named");
    let client = Peer::open_legacy(&name).expect("a client");
    client
        .open_port(
            &format!("{name} out"),
            source(),
            tutti_alsa::PortType::MIDI_GENERIC | tutti_alsa::PortType::APPLICATION,
        )
        .expect("a port");
    let port = rig.listed(&format!("{name} out"));
    assert_eq!(port.direction, PortDirection::Input);
}

/// A port is listed for the directions another client can subscribe to it: one that can only be
/// written to is an output, one that can only be read from an input.
#[test]
fn a_port_is_listed_in_the_direction_it_can_be_subscribed_to() {
    let _slot = crate::support::slot();
    let rig = Rig::open("direction");
    let reading = Device::legacy("reads", source());
    let writing = Device::legacy("writes", sink());
    assert_eq!(
        rig.listed(&reading.listed_as()).direction,
        PortDirection::Input
    );
    assert_eq!(
        rig.listed(&writing.listed_as()).direction,
        PortDirection::Output
    );
    // A port that cannot be subscribed to is no port to offer.
    let hidden = Device::legacy("hidden", PortCaps::READ | PortCaps::WRITE);
    let marker = Device::legacy("marker", sink());
    rig.listed(&marker.listed_as());
    assert!(
        rig.client
            .ports()
            .iter()
            .all(|port| port.name != hidden.listed_as())
    );
}

/// A client that exits is reported `Gone`, and is no longer listed.
#[test]
fn a_removed_port_is_reported_gone() {
    let _slot = crate::support::slot();
    let rig = Rig::open("gone");
    let device = Device::legacy("device", duplex());
    let port = rig.listed(&device.listed_as());
    let listed_as = device.listed_as();
    drop(device);
    rig.wait_for_event(|event| match event {
        Event::Gone(handle) if handle == port.id => Some(()),
        _ => None,
    });
    // By name: the sequencer gives the number to the next client, which another test may be.
    assert!(
        rig.client
            .ports()
            .iter()
            .all(|listed| listed.name != listed_as)
    );
}

/// A port that is replaced by an identical one is `Gone`, then `Present`: a handle never silently
/// names another device. The kernel gives a number it has just freed to the next client.
#[test]
fn a_replug_is_gone_then_present() {
    let _slot = crate::support::slot();
    let rig = Rig::open("replug");
    let name = unique("replug");
    let first = Peer::open_legacy(&name).expect("a client");
    first
        .open_port(
            "port",
            duplex(),
            tutti_alsa::PortType::MIDI_GENERIC | tutti_alsa::PortType::APPLICATION,
        )
        .expect("a port");
    let before = rig.listed(&format!("{name}: port"));
    // What was reported of the first port is read; what is read next is of the replug.
    while rig.client.next_event().is_some() {}
    drop(first);
    let second = Peer::open_legacy(&name).expect("a client");
    second
        .open_port(
            "port",
            duplex(),
            tutti_alsa::PortType::MIDI_GENERIC | tutti_alsa::PortType::APPLICATION,
        )
        .expect("a port");
    let after = Address::new(second.id(), tutti_alsa::PortId::new(0).unwrap());
    let after = tutti_midi_os::PortId::from(u64::from(after));
    // The old one goes before the new one appears, by whatever number it has.
    let mut gone = false;
    let ordered = rig.wait_for_event(|event| match event {
        Event::Gone(handle) if handle == before.id => {
            gone = true;
            None
        }
        Event::Present(port) if port.id == after => Some(gone),
        _ => None,
    });
    assert!(
        ordered,
        "the old port is gone before the new one is present"
    );
}

/// A client with a UMP Endpoint record is the protocol the record has in use, and carries what
/// the record says of its blocks.
#[test]
fn an_endpoint_record_gives_the_protocol_and_the_blocks() {
    let _slot = crate::support::slot();
    let rig = Rig::open("record");
    let name = unique("record");
    let peer = Peer::open(&name, MidiVersion::Midi2).expect("a UMP client");
    let published = endpoint_named(&name, Protocol::Midi2);
    peer.create_ump_endpoint(&published).expect("an Endpoint");
    // The Endpoint port, and a port per Group, are listed, each with the Endpoint's record.
    let port = rig.listed_where(|port| {
        port.endpoint.as_ref().is_some_and(|endpoint| {
            // The blocks follow the Endpoint: the listing that sees them is a later one.
            endpoint.name.as_deref() == Some(name.as_str()) && endpoint.blocks.len() == 1
        })
    });
    assert_eq!(port.protocol, Some(Protocol::Midi2));
    let endpoint = port.endpoint.expect("the record");
    assert_eq!(
        endpoint.protocol,
        Some(MaybeReserved::Value(Protocol::Midi2))
    );
    assert_eq!(endpoint.blocks.len(), 1);
    assert_eq!(endpoint.blocks[0].name.as_deref(), Some("Keys"));
    // What the record says of the block, as the sequencer keeps it.
    let given = published
        .function_block_infos()
        .next()
        .expect("the block")
        .info;
    let read = &endpoint.blocks[0].info;
    assert_eq!(read.direction, given.direction);
    assert_eq!(read.first_group, given.first_group);
    assert_eq!(read.groups_spanned, given.groups_spanned);
    assert_eq!(endpoint.protocols, Some(Protocols::Both));
}

/// This client's own clients are not listed: the engine's ports are never offered back.
#[test]
fn the_clients_own_ports_are_not_listed() {
    let _slot = crate::support::slot();
    let rig = Rig::open("own");
    let device = Device::ump("device", MidiVersion::Midi2, duplex());
    let port = rig.listed(&device.listed_as());
    let input = rig.client.open_input(&port).expect("an input");
    let output = rig.client.open_output(&port).expect("an output");
    // A client that is its own: the marker is listed after the others had every chance to be.
    let marker = Device::legacy("marker", sink());
    rig.listed(&marker.listed_as());
    for listed in rig.client.ports() {
        assert!(
            !listed.name.starts_with(&rig.name),
            "{} is this client's own",
            listed.name
        );
    }
    drop((input, output));
}
