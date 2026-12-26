use tutti_ump::function_block::Count;
use tutti_ump::stream::UmpVersion;

use super::*;
use tutti_alsa::MidiVersion as Version;
use tutti_ump::discovery::Protocols;

fn endpoint(protocol: Option<MaybeReserved<Protocol>>) -> EndpointReport {
    EndpointReport {
        name: None,
        version: Some(UmpVersion { major: 1, minor: 1 }),
        static_function_blocks: false,
        number_of_function_blocks: MaybeReserved::Value(Count::new(0).unwrap()),
        protocols: None,
        rx_jr: false,
        tx_jr: false,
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

/// The kernel delivers MIDI 1.0 to a client that declared it, or declared nothing (a legacy
/// client), whatever its record says. A client that declared MIDI 2.0 is in the protocol its
/// record has in use, and in MIDI 2.0 if the record names none or a reserved one.
#[test]
fn a_ports_protocol_is_what_the_kernel_delivers_to_it() {
    let versions = [None, Some(Version::Midi1), Some(Version::Midi2)];
    let declared = [Protocol::Midi1, Protocol::Midi1, Protocol::Midi2];
    for keeps_midi1 in [None, Some(false)] {
        let of = |record: Option<&EndpointReport>| {
            versions.map(|version| protocol_of(record, version, keeps_midi1))
        };
        assert_eq!(of(None), declared);
        assert_eq!(of(Some(&endpoint(None))), declared);
        let reserved = endpoint(Some(MaybeReserved::from_raw(0)));
        assert_eq!(of(Some(&reserved)), declared);
        for protocol in [Protocol::Midi1, Protocol::Midi2] {
            let record = endpoint(Some(MaybeReserved::Value(protocol)));
            assert_eq!(
                of(Some(&record)),
                [Protocol::Midi1, Protocol::Midi1, protocol]
            );
        }
    }
}

/// A port flagged to keep MIDI 1.0 (`SNDRV_SEQ_PORT_FLG_IS_MIDI1`, as a MIDI 1.0 Function
/// Block's port is) is in MIDI 1.0, whatever its client declared and its record says.
#[test]
fn a_port_that_keeps_midi1_is_in_midi1() {
    let record = endpoint(Some(MaybeReserved::Value(Protocol::Midi2)));
    for record in [None, Some(&record)] {
        assert_eq!(
            protocol_of(record, Some(Version::Midi2), Some(true)),
            Protocol::Midi1
        );
    }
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
