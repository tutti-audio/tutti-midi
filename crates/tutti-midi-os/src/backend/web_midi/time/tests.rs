use super::*;

/// A positive stamp is milliseconds from the origin of `performance.now()`.
#[test]
fn a_stamp_is_milliseconds() {
    assert_eq!(stamp(1.5), Some(Duration::from_micros(1500)));
    assert_eq!(stamp(1000.0), Some(Duration::from_secs(1)));
}

/// What is no time (0, a negative number, NaN, an infinity) is placed by when it was seen.
#[test]
fn zero_nan_negative_and_infinite_stamps_are_no_time() {
    for ms in [
        0.0,
        -0.0,
        -1.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MAX,
    ] {
        assert_eq!(stamp(ms), None, "{ms}");
    }
}

/// A time becomes the milliseconds the browser takes, and a stamp reads back as it was given to
/// the microsecond.
#[test]
fn a_time_is_milliseconds_and_reads_back() {
    assert_eq!(timestamp(Duration::from_secs(2)), 2000.0);
    let time = Duration::from_micros(123_456);
    assert_eq!(stamp(timestamp(time)), Some(time));
}

/// A reading of the clock is a time, and one that is no time is the origin.
#[test]
fn a_reading_is_a_time_and_a_non_time_is_the_origin() {
    assert_eq!(reading(2.0), Duration::from_millis(2));
    assert_eq!(reading(0.0), Duration::ZERO);
    assert_eq!(reading(f64::NAN), Duration::ZERO);
    assert_eq!(reading(-3.0), Duration::ZERO);
}
