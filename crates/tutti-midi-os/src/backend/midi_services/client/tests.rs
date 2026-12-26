use super::*;

/// A start that returns is what it returns, an error included.
#[test]
fn a_start_reports_what_it_returns() {
    assert!(catch_panic(|| Ok(())).is_ok());
    assert!(matches!(
        catch_panic(|| Err(Error::Closed)),
        Err(Error::Closed)
    ));
}

/// A start that panics is reported as `Panicked` at once: the panic does not unwind out of the
/// start thread, and the client is not left to wait out its bound and report a time out.
#[test]
fn a_start_that_panics_is_reported_as_panicked() {
    assert!(matches!(
        catch_panic(|| panic!("the start panics")),
        Err(Error::Panicked)
    ));
}
