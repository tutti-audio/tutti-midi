use super::*;

fn at(micros: u64) -> Instant {
    Instant::from_micros(micros)
}

/// What is scheduled ahead of the clock is counted, by the packets of every call.
#[test]
fn packets_ahead_of_the_clock_are_counted() {
    let mut scheduled = Scheduled::default();
    assert_eq!(scheduled.ahead(at(0)), 0);
    scheduled.add(at(100), 2, at(0));
    scheduled.add(at(100), 3, at(0));
    scheduled.add(at(300), 1, at(0));
    assert_eq!(scheduled.ahead(at(0)), 6);
    assert_eq!(scheduled.latest(at(0)), Some(at(300)));
}

/// A time that has come is delivered: it is no longer counted, and the time of `now` itself is
/// delivered.
#[test]
fn a_time_that_has_come_is_forgotten() {
    let mut scheduled = Scheduled::default();
    scheduled.add(at(100), 2, at(0));
    scheduled.add(at(300), 1, at(0));
    assert_eq!(scheduled.ahead(at(99)), 3);
    assert_eq!(scheduled.ahead(at(100)), 1);
    assert_eq!(scheduled.latest(at(100)), Some(at(300)));
    assert_eq!(scheduled.ahead(at(300)), 0);
    assert_eq!(scheduled.latest(at(300)), None);
}

/// A call scheduled for a time that has come already is not scheduled.
#[test]
fn a_time_already_come_is_not_noted() {
    let mut scheduled = Scheduled::default();
    scheduled.add(at(50), 4, at(60));
    scheduled.add(at(60), 4, at(60));
    assert_eq!(scheduled.ahead(at(0)), 0);
}
