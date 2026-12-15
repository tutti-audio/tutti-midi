use super::*;

#[test]
fn a_handle_round_trips_its_number_and_names_its_port() {
    let port = Port {
        handle: PortHandle::from(42),
        identity: OsPortIdentity::alsa("a", "b"),
        name: "a: b".into(),
        direction: PortDirection::Input,
        protocol: Protocol::Midi1,
        endpoint: None,
    };
    assert_eq!(u64::from(PortHandle::from(&port)), 42);
    assert!(PortHandle::from(1) < PortHandle::from(2));
}

/// A direction allows what it names, and a bidirectional port both.
#[test]
fn a_direction_allows_what_it_names() {
    assert!(PortDirection::Input.is_input() && !PortDirection::Input.is_output());
    assert!(!PortDirection::Output.is_input() && PortDirection::Output.is_output());
    assert!(PortDirection::Bidirectional.is_input() && PortDirection::Bidirectional.is_output());
}
