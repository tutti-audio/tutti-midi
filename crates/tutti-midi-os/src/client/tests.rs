use super::*;

/// A status is open until it is closed or fails, and says so once.
#[test]
fn a_status_closes_once() {
    let status = Status::default();
    assert!(!status.is_closed());
    assert!(status.close(), "the first close finds it open");
    assert!(!status.close(), "the second finds it closed");
    assert!(status.is_closed());
    assert!(status.error().is_none(), "a close is no error");
}

/// The first error is the one kept, and an error closes.
#[test]
fn a_status_keeps_the_first_error() {
    let status = Status::default();
    assert!(status.fail(Error::Panicked));
    assert!(!status.fail(Error::Denied));
    assert!(status.is_closed());
    assert!(matches!(status.error(), Some(Error::Panicked)));
    // Closing after failing keeps the error.
    assert!(!status.close());
    assert!(matches!(status.error(), Some(Error::Panicked)));
}

/// `Client`, the handles and what they share are shared between threads.
#[test]
fn the_client_and_its_handles_are_send_and_sync() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Client>();
    send_sync::<Input>();
    send_sync::<Output>();
    send_sync::<Builder>();
    send_sync::<Port>();
    send_sync::<Event>();
    send_sync::<crate::Arrival>();
    send_sync::<crate::EndpointInfo>();
    send_sync::<Error>();
}

/// `Published` is `Send` and `Sync` off macOS.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_published_endpoint_is_send_and_sync() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Published>();
}
