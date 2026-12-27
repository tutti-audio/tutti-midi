use super::*;

/// A byte is ten bits at 31.25 kbaud, 320 microseconds (MIDI 1.0 Detailed Specification,
/// Hardware): the bound is that for every byte, and a second of slack.
#[test]
fn the_bound_is_the_wire_time_of_the_bytes_and_the_slack() {
    assert_eq!(sysex_timeout(0), Duration::from_secs(1));
    assert_eq!(sysex_timeout(3), Duration::from_micros(1_000_960));
    assert_eq!(sysex_timeout(3000), Duration::from_micros(1_960_000));
}
