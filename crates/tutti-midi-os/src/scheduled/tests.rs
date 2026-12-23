use std::time::Duration;

use super::*;
use crate::Builder;
use crate::test_support::Fixture;

fn instant(micros: u64) -> Instant {
    Instant::from_micros(micros)
}

/// What is scheduled ahead of the clock is counted, by the packets of every call.
#[test]
fn packets_ahead_of_the_clock_are_counted() {
    let mut scheduled = Scheduled::new(100);
    assert_eq!(scheduled.pending(instant(0)), 0);
    assert!(scheduled.reserve(instant(100), 2, instant(0)));
    assert!(scheduled.reserve(instant(100), 3, instant(0)));
    assert!(scheduled.reserve(instant(300), 1, instant(0)));
    assert_eq!(scheduled.pending(instant(0)), 6);
    assert_eq!(scheduled.latest(instant(0)), Some(instant(300)));
}

/// A time that has come is delivered: it is no longer counted, and the time of `now` itself is
/// delivered.
#[test]
fn a_time_that_has_come_is_forgotten() {
    let mut scheduled = Scheduled::new(100);
    assert!(scheduled.reserve(instant(100), 2, instant(0)));
    assert!(scheduled.reserve(instant(300), 1, instant(0)));
    assert_eq!(scheduled.pending(instant(99)), 3);
    assert_eq!(scheduled.pending(instant(100)), 1);
    assert_eq!(scheduled.latest(instant(100)), Some(instant(300)));
    assert_eq!(scheduled.pending(instant(300)), 0);
    assert_eq!(scheduled.latest(instant(300)), None);
}

/// A call scheduled for a time that has come already is not scheduled.
#[test]
fn a_time_already_come_is_not_noted() {
    let mut scheduled = Scheduled::new(100);
    assert!(scheduled.reserve(instant(50), 4, instant(60)));
    assert!(scheduled.reserve(instant(60), 4, instant(60)));
    assert_eq!(scheduled.pending(instant(0)), 0);
}

/// What the capacity cannot hold is refused whole and not noted; packets released free their room,
/// and a time that has come always fits.
#[test]
fn the_packets_ahead_are_bounded_by_the_capacity() {
    let mut scheduled = Scheduled::new(5);
    assert!(scheduled.reserve(instant(100), 3, instant(0)));
    assert!(
        !scheduled.reserve(instant(200), 3, instant(0)),
        "3 and 3 pass 5"
    );
    assert_eq!(
        scheduled.pending(instant(0)),
        3,
        "the refused call was not noted"
    );
    assert!(
        scheduled.reserve(instant(200), 2, instant(0)),
        "3 and 2 are 5"
    );
    assert!(!scheduled.reserve(instant(300), 1, instant(0)), "full");
    assert!(
        scheduled.reserve(instant(0), 9, instant(0)),
        "a time that has come is not noted"
    );
    scheduled.release(instant(100), 3);
    assert_eq!(scheduled.pending(instant(0)), 2);
    assert_eq!(scheduled.latest(instant(0)), Some(instant(200)));
    assert!(scheduled.reserve(instant(300), 3, instant(0)));
    // What has been delivered makes room again.
    assert!(scheduled.reserve(instant(400), 5, instant(300)));
    let mut none = Scheduled::new(0);
    assert!(!none.reserve(instant(10), 1, instant(0)));
    assert!(Scheduled::new(usize::MAX).reserve(instant(10), usize::MAX, instant(0)));
}

/// Nothing ahead is nothing to wait for; packets still ahead at the close timeout are given up on,
/// counted lost in the output's `unsent` and in the error, and the given-up call runs.
#[test]
fn a_wait_for_the_schedule_gives_up_at_the_timeout_and_counts_what_is_ahead() {
    let fixture = Fixture::new(&Builder::new().close_timeout(Duration::from_millis(5)));
    let (sink, state) = fixture.output();
    let scheduled = Mutex::new(Scheduled::new(10));
    assert!(
        wait_for_schedule(&scheduled, &fixture.context, &sink, || panic!(
            "nothing ahead"
        ))
        .is_ok()
    );
    let far = fixture.context.now() + Duration::from_secs(3600);
    assert!(scheduled.lock().reserve(far, 3, fixture.context.now()));
    let mut unscheduled = false;
    let result = wait_for_schedule(&scheduled, &fixture.context, &sink, || unscheduled = true);
    assert!(unscheduled);
    assert!(matches!(result, Err(Error::TimedOut { unsent, .. }) if unsent == Losses::lost(3)));
    assert_eq!(state.unsent(), Losses::lost(3));
}
