use std::time::Duration;

use super::*;

fn ten_megahertz() -> TimestampFrequency {
    TimestampFrequency::new(10_000_000).unwrap()
}

/// A time ahead of the pairing is that many ticks after the pairing's reading, and the ticks never
/// last less than the time asked.
#[test]
fn a_time_ahead_is_ticks_after_the_pairing() {
    let frequency = ten_megahertz();
    // The service's clock read 5 s when the client's read 1 s.
    let pairing = Pairing::new(Instant::from_micros(1_000_000), Duration::from_secs(5));
    let mut departures = Departures::default();
    let mut ticks = |at| {
        ticks_at(
            frequency,
            &mut departures,
            pairing,
            Instant::from_micros(at),
        )
    };
    assert_eq!(
        ticks(3_000_000),
        Some(70_000_000),
        "2 s ahead of the reading: 7 s on the service's clock"
    );
    assert_eq!(
        ticks(1_000_000),
        Some(50_000_000),
        "the pairing's own instant is its own reading"
    );
}
