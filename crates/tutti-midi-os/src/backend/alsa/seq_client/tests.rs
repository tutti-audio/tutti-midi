use super::*;

/// An input is opened in the protocol in use.
#[test]
fn a_client_is_opened_in_the_protocol_of_its_port() {
    assert_eq!(version_for(Protocol::Midi1), UmpVersion::Midi1);
    assert_eq!(version_for(Protocol::Midi2), UmpVersion::Midi2);
}

/// A client is not released until it is closed: the signal is given when it drops.
#[test]
fn the_signal_is_given_when_it_drops() {
    let latch = Arc::new(Latch::<()>::default());
    assert!(
        latch.wait(std::time::Duration::from_millis(1)).is_none(),
        "not closed: the wait ends at its bound"
    );
    drop(SignalOnDrop(Arc::clone(&latch)));
    assert!(latch.wait(std::time::Duration::ZERO).is_some());
}
