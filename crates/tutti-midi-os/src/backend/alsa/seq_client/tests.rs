use std::sync::Arc;

use super::*;

/// A client is not released until the signal is given, and the waiter wakes when it is.
#[test]
fn a_waiter_wakes_when_the_signal_is_given() {
    let latch = Arc::new(Latch::default());
    assert!(
        !latch.wait(Duration::from_millis(1)),
        "not latch: the wait ends at its bound"
    );
    let signal = SignalOnDrop(Arc::clone(&latch));
    let waiter = {
        let latch = Arc::clone(&latch);
        std::thread::spawn(move || latch.wait(Duration::from_secs(30)))
    };
    drop(signal);
    assert!(waiter.join().unwrap());
    assert!(latch.wait(Duration::ZERO), "a signal given stays given");
}

/// An input is opened in the protocol in use.
#[test]
fn a_client_is_opened_in_the_protocol_of_its_port() {
    assert_eq!(version_for(Protocol::Midi1), UmpVersion::Midi1);
    assert_eq!(version_for(Protocol::Midi2), UmpVersion::Midi2);
}
