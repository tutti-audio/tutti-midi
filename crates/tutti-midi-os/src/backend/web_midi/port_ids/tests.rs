use super::*;

/// A port keeps its id for as long as the table lives, and two ports have two.
#[test]
fn a_port_keeps_its_id_and_two_ports_have_two() {
    let mut ids = PortIds::default();
    let a = ids.id_of(PortDirection::Input, "a");
    let b = ids.id_of(PortDirection::Input, "b");
    assert_ne!(a, b);
    assert_eq!(ids.id_of(PortDirection::Input, "a"), a);
    assert_eq!(ids.id_of(PortDirection::Input, "b"), b);
}

/// An input and an output may share a `MIDIPort.id`, and are two ports.
#[test]
fn an_input_and_an_output_with_one_key_are_two_ports() {
    let mut ids = PortIds::default();
    let input = ids.id_of(PortDirection::Input, "same");
    let output = ids.id_of(PortDirection::Output, "same");
    assert_ne!(input, output);
}

/// An id gives back what it was made for, and one that was never made gives nothing.
#[test]
fn an_id_names_its_port() {
    let mut ids = PortIds::default();
    let id = ids.id_of(PortDirection::Output, "x");
    assert_eq!(
        ids.key_of(id),
        Some(&(PortDirection::Output, "x".to_owned()))
    );
    assert_eq!(ids.key_of(PortId::from(9)), None);
}
