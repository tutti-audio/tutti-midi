use super::*;

fn start() -> (Start, web_time::Instant) {
    let began = web_time::Instant::now();
    (Start::new(began, Duration::from_secs(10)), began)
}

/// Before the bound and with nothing reported the start waits for what is left of the bound.
#[test]
fn a_start_that_has_not_reported_waits_for_the_rest_of_its_bound() {
    let (start, began) = start();
    let Progress::Waiting(left) = start.progress(began + Duration::from_secs(4), None) else {
        panic!("waiting");
    };
    assert_eq!(left, Duration::from_secs(6));
    assert!(
        matches!(start.progress(began, None), Progress::Waiting(all) if all == Duration::from_secs(10))
    );
}

/// A start that reports success within the bound is ready.
#[test]
fn a_start_that_reports_success_in_time_is_ready() {
    let (start, began) = start();
    let reported = Ok(());
    assert!(matches!(
        start.progress(began + Duration::from_secs(9), Some(&reported)),
        Progress::Ready
    ));
}

/// A start that reports an error in time ends with that error.
#[test]
fn a_start_that_reports_an_error_in_time_fails_with_it() {
    let (start, began) = start();
    let reported = Err(Error::Unavailable(crate::Unavailable::ServiceNotRunning));
    assert!(matches!(
        start.progress(began + Duration::from_secs(1), Some(&reported)),
        Progress::Failed(Error::Unavailable(crate::Unavailable::ServiceNotRunning))
    ));
}

/// At the bound, and after it, the start has timed out: with nothing reported, and with a report
/// that came too late, success or not.
#[test]
fn a_start_past_its_bound_has_timed_out_whatever_it_reports() {
    let (start, began) = start();
    let at_bound = began + Duration::from_secs(10);
    assert!(matches!(start.progress(at_bound, None), Progress::TimedOut));
    assert!(matches!(
        start.progress(at_bound + Duration::from_secs(5), Some(&Ok(()))),
        Progress::TimedOut
    ));
    assert!(matches!(
        start.progress(at_bound, Some(&Err(Error::Closed))),
        Progress::TimedOut
    ));
    assert!(matches!(
        start.progress(began + Duration::from_nanos(9_999_999_999), None),
        Progress::Waiting(left) if left == Duration::from_nanos(1)
    ));
}
