use tutti_ump::function_block::Count;
use tutti_ump::stream::UmpVersion;

use super::*;
use tutti_alsa::MidiVersion as Version;
use tutti_ump::discovery::Protocols;

fn endpoint(protocol: Option<MaybeReserved<Protocol>>) -> EndpointInfo {
    EndpointInfo {
        name: None,
        version: Some(UmpVersion { major: 1, minor: 1 }),
        has_static_function_blocks: false,
        number_of_function_blocks: MaybeReserved::Value(Count::new(0).unwrap()),
        protocols: None,
        can_receive_jr_timestamps: false,
        can_transmit_jr_timestamps: false,
        protocol,
        identity: None,
        product_instance_id: None,
        blocks: Vec::new(),
    }
}

/// A port is listed for the directions another client can subscribe to; readable alone, with no
/// subscribe permission, is not listed.
#[test]
fn a_port_is_listed_for_the_directions_it_can_be_subscribed_to() {
    let read = PortCaps::READ | PortCaps::SUBS_READ;
    let write = PortCaps::WRITE | PortCaps::SUBS_WRITE;
    assert_eq!(direction_of(read), Some(PortDirection::Input));
    assert_eq!(direction_of(write), Some(PortDirection::Output));
    assert_eq!(
        direction_of(read | write),
        Some(PortDirection::Bidirectional)
    );
    assert_eq!(
        direction_of(PortCaps::READ),
        None,
        "readable, not subscribable"
    );
    assert_eq!(direction_of(PortCaps::WRITE | PortCaps::SUBS_READ), None);
    assert_eq!(
        direction_of(PortCaps::SUBS_READ | PortCaps::SUBS_WRITE),
        None
    );
}

/// `aconnect -l` shows `Client: Port`, unless the port's name already starts with the client's.
#[test]
fn a_name_is_the_client_then_the_port_unless_the_port_repeats_the_client() {
    assert_eq!(display_name("Keystep", "MIDI 1"), "Keystep: MIDI 1");
    assert_eq!(display_name("Keystep", "Keystep MIDI 1"), "Keystep MIDI 1");
    assert_eq!(display_name("", "Port"), "Port");
}

/// A client's protocol is the one its record has in use, whatever it declared, and a record that names
/// none is `None`. With no record it is the one the client declared, and a legacy client, which
/// declares none, is in MIDI 1.0.
#[test]
fn a_clients_protocol_is_what_the_sequencer_reports() {
    let versions = [None, Some(Version::Midi1), Some(Version::Midi2)];
    for version in versions {
        assert_eq!(protocol_of(Some(&endpoint(None)), version), None);
        for protocol in [Protocol::Midi1, Protocol::Midi2] {
            let record = endpoint(Some(MaybeReserved::Value(protocol)));
            assert_eq!(protocol_of(Some(&record), version), Some(protocol));
        }
    }
    assert_eq!(
        versions.map(|version| protocol_of(None, version)),
        [Protocol::Midi1, Protocol::Midi1, Protocol::Midi2].map(Some)
    );
}

/// The protocols a client supports are its record's, else only the one it is in.
#[test]
fn a_clients_protocols_are_its_records_or_the_one_it_is_in() {
    let mut record = endpoint(None);
    record.protocols = Some(Protocols::Both);
    assert_eq!(
        protocols_of(Some(&record), Some(Version::Midi2)),
        Some(Protocols::Both)
    );
    record.protocols = None;
    assert_eq!(protocols_of(Some(&record), Some(Version::Midi2)), None);
    assert_eq!(protocols_of(None, None), Some(Protocols::Midi1));
    assert_eq!(
        protocols_of(None, Some(Version::Midi1)),
        Some(Protocols::Midi1)
    );
    assert_eq!(
        protocols_of(None, Some(Version::Midi2)),
        Some(Protocols::Midi2)
    );
}

/// A handle is the address's number, and names it back; a number that is no address names none.
#[test]
fn a_handle_names_the_address_it_came_from() {
    let address = Address::new(
        ClientId::new(14).unwrap(),
        tutti_alsa::PortId::new(2).unwrap(),
    );
    let handle = port_id(address);
    assert_eq!(u64::from(handle), (14 << 32) | 2);
    assert_eq!(port_address(handle), Some(address));
    assert_eq!(port_address(PortId::from(1 << 40)), None);
    assert_eq!(port_address(PortId::from(0x1_0000_0000 * 300)), None);
}
