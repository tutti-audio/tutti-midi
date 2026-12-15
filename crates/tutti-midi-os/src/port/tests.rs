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
        Some(Protocols::Midi1),
        Some(Protocol::Midi1),
    );
    assert_eq!(port.id, PortId::from(3));
    assert_eq!(port.name, "P");
    assert_eq!(port.protocols, Some(Protocols::Midi1));
    assert_eq!(port.protocol, Some(Protocol::Midi1));
    assert!(port.endpoint.is_none());
}
