use super::*;

#[test]
fn a_handle_round_trips_its_number_and_names_its_port() {
    let port = Port {
        id: PortId::from(42),
        identity: OsPortIdentity::alsa("a", "b"),
        name: "a: b".into(),
        direction: PortDirection::Input,
        protocols: Some(Protocols::Midi1),
        protocol: Some(Protocol::Midi1),
        endpoint: None,
    };
    assert_eq!(u64::from(PortId::from(&port)), 42);
    assert!(PortId::from(1) < PortId::from(2));
}

/// A direction allows what it names, and a bidirectional port both.
#[test]
fn a_direction_allows_what_it_names() {
    assert!(PortDirection::Input.is_input() && !PortDirection::Input.is_output());
    assert!(!PortDirection::Output.is_input() && PortDirection::Output.is_output());
    assert!(PortDirection::Bidirectional.is_input() && PortDirection::Bidirectional.is_output());
}

/// `Port::new` keeps what it is given and has no endpoint record.
#[test]
fn a_new_port_keeps_its_fields_and_has_no_endpoint() {
    let port = Port::new(
        PortId::from(3),
        OsPortIdentity::Other("p".into()),
        "P",
        PortDirection::Output,
    )
    .with_protocols(Protocols::Midi1)
    .with_protocol(Protocol::Midi1);
    assert_eq!(port.id, PortId::from(3));
    assert_eq!(port.name, "P");
    assert_eq!(port.protocols, Some(Protocols::Midi1));
    assert_eq!(port.protocol, Some(Protocol::Midi1));
    assert!(port.endpoint.is_none());
}

/// An id prints as its number, a direction in words, as an error shows them.
#[test]
fn an_id_and_a_direction_print_as_words() {
    assert_eq!(PortId::from(42).to_string(), "42");
    assert_eq!(PortDirection::Input.to_string(), "input");
    assert_eq!(PortDirection::Output.to_string(), "output");
    assert_eq!(PortDirection::Bidirectional.to_string(), "input and output");
}

/// A port in a protocol is carried in it, and one with none agreed is never narrowed to MIDI 1.0.
#[test]
fn a_port_with_no_protocol_agreed_is_carried_in_midi2() {
    assert_eq!(protocol_to_ask(Some(Protocol::Midi1)), Protocol::Midi1);
    assert_eq!(protocol_to_ask(Some(Protocol::Midi2)), Protocol::Midi2);
    assert_eq!(protocol_to_ask(None), Protocol::Midi2);
}
