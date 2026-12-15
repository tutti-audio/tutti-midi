use std::sync::Arc;

use super::*;

/// A client is not released until the signal is given, and the waiter wakes when it is.
#[test]
fn a_waiter_wakes_when_the_signal_is_given() {
    let released = Arc::new(Released::default());
    assert!(
        !released.wait(Duration::from_millis(1)),
        "not released: the wait ends at its bound"
    );
    let signal = SignalOnDrop(Arc::clone(&released));
    let waiter = {
        let released = Arc::clone(&released);
        std::thread::spawn(move || released.wait(Duration::from_secs(30)))
    };
    drop(signal);
    assert!(waiter.join().unwrap());
    assert!(released.wait(Duration::ZERO), "a signal given stays given");
}

/// An input is opened in the protocol in use.
#[test]
fn a_client_is_opened_in_the_protocol_of_its_port() {
    assert_eq!(version_for(Protocol::Midi1), UmpVersion::Midi1);
    assert_eq!(version_for(Protocol::Midi2), UmpVersion::Midi2);
}
