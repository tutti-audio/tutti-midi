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
    assert!(!status.fail(Error::PermissionDenied));
    assert!(status.is_closed());
    assert!(matches!(status.error(), Some(Error::Panicked)));
    // Closing after failing keeps the error.
    assert!(!status.close());
    assert!(matches!(status.error(), Some(Error::Panicked)));
}
