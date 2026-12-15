use super::*;

/// An input is opened in the protocol in use.
#[test]
fn a_client_is_opened_in_the_protocol_of_its_port() {
    assert_eq!(version_for(Some(Protocol::Midi1)), UmpVersion::Midi1);
    assert_eq!(version_for(Some(Protocol::Midi2)), UmpVersion::Midi2);
    // None agreed: nothing is claimed, and the client takes what the kernel converts to.
    assert_eq!(version_for(None), UmpVersion::Midi1);
}

/// A client is not released until it is closed: the signal is given when it drops.
#[test]
fn the_signal_is_given_when_it_drops() {
    let one_shot = Arc::new(OneShot::<()>::default());
    assert!(
        one_shot.wait(std::time::Duration::from_millis(1)).is_none(),
        "not closed: the wait ends at its bound"
    );
    drop(SignalOnDrop(Arc::clone(&one_shot)));
    assert!(one_shot.wait(std::time::Duration::ZERO).is_some());
}
