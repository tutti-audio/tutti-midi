use super::*;

/// A byte takes 320 microseconds on a MIDI 1.0 wire, so three take 960: a millisecond, and the
/// bound counts one more and a second of slack.
#[test]
fn the_bound_is_a_millisecond_a_three_bytes_and_one_more_plus_the_slack() {
    assert_eq!(sysex_timeout(0), Duration::from_millis(1001));
    assert_eq!(sysex_timeout(2), Duration::from_millis(1001));
    assert_eq!(sysex_timeout(3), Duration::from_millis(1002));
    assert_eq!(sysex_timeout(10), Duration::from_millis(1004));
    assert_eq!(sysex_timeout(3000), Duration::from_millis(2001));
}

/// The bound is never less than the wire needs: three bytes at 320 microseconds are under the
/// millisecond it counts for them.
#[test]
fn the_bound_is_never_less_than_the_wire_needs() {
    for bytes in [1_usize, 2, 3, 7, 100, 4096, 65_538] {
        let wire = Duration::from_micros(320 * u64::try_from(bytes).unwrap());
        assert!(sysex_timeout(bytes) > wire, "{bytes} bytes");
    }
}
