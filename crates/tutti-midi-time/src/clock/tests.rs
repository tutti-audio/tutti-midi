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

/// A reading more than `u64::MAX` microseconds past the origin saturates at `u64::MAX`; one
/// microsecond fewer than that is still exact.
#[test]
fn a_reading_past_the_range_of_an_instant_saturates() {
    let clock = Clock::new();
    // 20 trillion seconds are 2 * 10^19 microseconds, past u64::MAX (about 1.8 * 10^19).
    let far = clock
        .origin
        .checked_add(Duration::from_secs(20_000_000_000_000))
        .expect("the program clock holds 20 trillion seconds");
    assert_eq!(clock.at(far).as_micros(), u64::MAX);
    let last = clock
        .origin
        .checked_add(Duration::from_micros(u64::MAX))
        .expect("the program clock holds u64::MAX microseconds");
    assert_eq!(clock.at(last).as_micros(), u64::MAX);
    let before = clock.origin + Duration::from_micros(u64::MAX - 1);
    assert_eq!(clock.at(before).as_micros(), u64::MAX - 1);
}

/// On a 64-bit target the program clock holds the whole range of an `Instant`, so `to_os` has
/// a reading for the largest one.
#[cfg(target_pointer_width = "64")]
#[test]
fn the_largest_instant_has_a_reading_on_a_64_bit_target() {
    let clock = Clock::new();
    let largest = Instant::from_micros(u64::MAX);
    let reading = clock
        .to_os(largest)
        .expect("a 64-bit program clock holds it");
    assert_eq!(clock.at(reading), largest);
}
