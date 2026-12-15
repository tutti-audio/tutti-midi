use super::*;

/// An input is opened in the protocol in use, so the kernel converts nothing the port speaks
/// natively: a legacy source arrives as MIDI 1.0 UMP.
#[test]
fn a_client_is_opened_in_the_protocol_of_its_port() {
    assert_eq!(version_for(Protocol::Midi1), UmpVersion::Midi1);
    assert_eq!(version_for(Protocol::Midi2), UmpVersion::Midi2);
}
