use tutti_ump::function_block::Count;
use tutti_ump::stream::{EndpointInfo as Info, UmpVersion};

use super::*;

fn endpoint(protocol: Option<MaybeReserved<Protocol>>) -> EndpointInfo {
    EndpointInfo {
        name: None,
        info: Info {
            version: UmpVersion { major: 1, minor: 1 },
            static_function_blocks: false,
            number_of_function_blocks: MaybeReserved::Value(Count::new(0).unwrap()),
            protocols: None,
            rx_jr: false,
            tx_jr: false,
        },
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

/// A client is MIDI 2.0 only if its record says it is in use; a legacy client, a MIDI 1.0
/// record, a record with no protocol and a reserved protocol are MIDI 1.0.
#[test]
fn a_client_is_midi2_only_on_the_evidence_of_its_record() {
    assert_eq!(protocol_of(None), Protocol::Midi1);
    assert_eq!(protocol_of(Some(&endpoint(None))), Protocol::Midi1);
    assert_eq!(
        protocol_of(Some(&endpoint(Some(MaybeReserved::Value(Protocol::Midi1))))),
        Protocol::Midi1
    );
    assert_eq!(
        protocol_of(Some(&endpoint(Some(MaybeReserved::Value(Protocol::Midi2))))),
        Protocol::Midi2
    );
}

/// A handle is the address's number, and names it back; a number that is no address names none.
#[test]
fn a_handle_names_the_address_it_came_from() {
    let address = Address::new(
        ClientId::new(14).unwrap(),
        tutti_alsa::PortId::new(2).unwrap(),
    );
    let handle = handle_of(address);
    assert_eq!(u64::from(handle), (14 << 32) | 2);
    assert_eq!(address_of(handle), Some(address));
    assert_eq!(address_of(PortHandle::from(1 << 40)), None);
    assert_eq!(address_of(PortHandle::from(0x1_0000_0000 * 300)), None);
}
