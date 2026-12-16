use std::time::Duration;

use super::*;

/// A reading is counted from the origin, in microseconds.
#[test]
fn a_reading_is_the_microseconds_since_the_origin() {
    let clock = Clock::new();
    let origin = clock.origin;
    assert_eq!(clock.at(origin).as_micros(), 0);
    assert_eq!(
        clock.at(origin + Duration::from_millis(3)).as_micros(),
        3_000
    );
}

/// A reading before the origin is the origin, never a wrapped number.
#[test]
fn a_reading_before_the_origin_is_the_origin() {
    let before = web_time::Instant::now();
    let clock = Clock::new();
    assert_eq!(clock.at(before).as_micros(), 0);
}

/// The clock does not run backward.
#[test]
fn the_clock_never_runs_backward() {
    let clock = Clock::new();
    let mut last = clock.now();
    for _ in 0..1_000 {
        let now = clock.now();
        assert!(now >= last);
        last = now;
    }
}

/// An instant converts to the reading it was made from.
#[test]
fn an_instant_converts_back_to_its_reading() {
    let clock = Clock::new();
    let reading = clock.origin + Duration::from_millis(7);
    assert_eq!(clock.to_os(clock.at(reading)), Some(reading));
}
