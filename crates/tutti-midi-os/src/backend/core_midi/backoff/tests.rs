use super::*;

const BOUND: Duration = Duration::from_secs(10);

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// The waits the schedule makes after `count` failures with a gone server, each at the instant the
/// one before made due.
fn waits(mut backoff: Backoff, count: usize, start: Instant) -> Vec<Duration> {
    let mut now = start;
    let mut waits = Vec::new();
    for _ in 0..count {
        assert_eq!(backoff.step(now), Step::Attempt);
        assert_eq!(backoff.failed(Some(SERVER_GONE), now), AfterFailure::Retry);
        waits.push(backoff.deadline() - now);
        now = backoff.deadline();
    }
    waits
}

/// The waits double from 100 ms and stop at one second.
#[test]
fn the_waits_double_to_one_second() {
    let start = Instant::now();
    assert_eq!(
        waits(Backoff::new(start, BOUND, None), 6, start),
        vec![ms(100), ms(200), ms(400), ms(800), ms(1000), ms(1000)]
    );
}

/// The first attempt is due at the start.
#[test]
fn the_first_attempt_is_due_at_the_start() {
    let start = Instant::now();
    let backoff = Backoff::new(start, BOUND, None);
    assert_eq!(backoff.deadline(), start);
    assert_eq!(backoff.step(start), Step::Attempt);
}

/// The bound is a timeout at the bound and an attempt a nanosecond before it.
#[test]
fn the_bound_is_a_timeout_at_the_bound_and_an_attempt_a_nanosecond_before() {
    let start = Instant::now();
    let backoff = Backoff::new(start, BOUND, None);
    assert_ne!(
        backoff.step(start + BOUND - Duration::from_nanos(1)),
        Step::TimedOut
    );
    assert_eq!(backoff.step(start + BOUND), Step::TimedOut);
    assert_eq!(backoff.step(start + BOUND + ms(1)), Step::TimedOut);
}

/// The deadline never goes back and never passes the bound: the last wait is cut to it.
#[test]
fn the_deadline_never_decreases_and_never_passes_the_bound() {
    let start = Instant::now();
    let mut backoff = Backoff::new(start, BOUND, None);
    let mut now = start;
    let mut before = backoff.deadline();
    while backoff.step(now) == Step::Attempt {
        assert_eq!(backoff.failed(Some(SERVER_GONE), now), AfterFailure::Retry);
        assert!(backoff.deadline() >= before);
        assert!(backoff.deadline() <= start + BOUND);
        before = backoff.deadline();
        now = backoff.deadline();
    }
    assert_eq!(now, start + BOUND);
    assert_eq!(backoff.step(now), Step::TimedOut);
}

/// A poll before the deadline waits.
#[test]
fn a_poll_before_the_deadline_waits() {
    let start = Instant::now();
    let mut backoff = Backoff::new(start, BOUND, None);
    assert_eq!(
        backoff.failed(Some(SERVER_GONE), start),
        AfterFailure::Retry
    );
    assert_eq!(backoff.step(start + ms(99)), Step::Wait);
    assert_eq!(backoff.step(start + ms(100)), Step::Attempt);
}

/// Only a gone server is retried: any other status, and a failure with none, is final.
#[test]
fn only_a_gone_server_is_retried() {
    let start = Instant::now();
    for status in [-1, 0, -303, -305, -10844, i32::MIN, i32::MAX] {
        assert_eq!(
            Backoff::new(start, BOUND, None).failed(Some(status), start),
            AfterFailure::Fail,
            "status {status}"
        );
    }
    assert_eq!(
        Backoff::new(start, BOUND, None).failed(None, start),
        AfterFailure::Fail
    );
}

/// The schedule covers a five second restart of the server.
#[test]
fn the_schedule_covers_a_five_second_restart() {
    let start = Instant::now();
    let mut backoff = Backoff::new(start, BOUND, None);
    let mut now = start;
    while now < start + Duration::from_secs(5) {
        assert_eq!(
            backoff.step(now),
            Step::Attempt,
            "gave up before the server was back"
        );
        assert_eq!(backoff.failed(Some(SERVER_GONE), now), AfterFailure::Retry);
        now = backoff.deadline();
    }
}

/// A creation that starts within the bound of an earlier window that ran out makes one attempt;
/// after the bound it has a full window again.
#[test]
fn a_creation_soon_after_a_failed_window_makes_one_attempt() {
    let last_timeout = Instant::now();
    let soon = Backoff::new(last_timeout + ms(1), BOUND, Some(last_timeout));
    assert!(!soon.made_a_window());
    let mut soon = soon;
    assert_eq!(
        soon.failed(Some(SERVER_GONE), last_timeout + ms(1)),
        AfterFailure::Fail
    );
    let later = Backoff::new(last_timeout + BOUND, BOUND, Some(last_timeout));
    assert!(later.made_a_window());
}
