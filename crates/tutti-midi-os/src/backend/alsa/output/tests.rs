use tutti_alsa::{Error as AlsaError, Operation};

use super::*;

fn failed(errno: i32) -> AlsaError {
    AlsaError::Call {
        operation: Operation::ConnectTo,
        code: -errno,
    }
}

/// A subscription that another client holds is `ResourceBusy`; one to a port that went away is
/// `NotFound`, naming the handle; anything else is the call that failed, with its code.
#[test]
fn a_refused_subscription_is_named_for_its_cause() {
    let handle = PortHandle::from(77);
    assert!(matches!(
        subscription_error(failed(16), handle),
        Error::ResourceBusy
    ));
    assert!(matches!(subscription_error(failed(2), handle), Error::NotFound(h) if h == handle));
    assert!(matches!(subscription_error(failed(6), handle), Error::NotFound(h) if h == handle));
    let other = subscription_error(failed(1), handle);
    assert_eq!(other.raw_os_error(), Some(-1));
    assert!(matches!(other, Error::Os { .. }));
}
