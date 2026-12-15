use super::*;

fn ten_megahertz() -> TimestampFrequency {
    TimestampFrequency::new(10_000_000).unwrap()
}

/// A tick of a 10 MHz clock lasts 100 ns, so a stamp is its ticks times that since the origin.
#[test]
fn ticks_are_the_time_since_the_origin() {
    assert_eq!(
        since_origin(ten_megahertz(), 10_000_000),
        Some(Duration::from_secs(1))
    );
    assert_eq!(since_origin(ten_megahertz(), 0), Some(Duration::ZERO));
}

/// A time ahead of the pairing is that many ticks after the pairing's reading, and the ticks never
/// last less than the time asked.
#[test]
fn a_time_ahead_is_ticks_after_the_pairing() {
    let frequency = ten_megahertz();
    // The service's clock read 5 s when the client's read 1 s.
    let pairing = Pairing::new(Instant::from_micros(1_000_000), Duration::from_secs(5));
    assert_eq!(
        ticks_at(frequency, pairing, Instant::from_micros(3_000_000)),
        Some(70_000_000),
        "2 s ahead of the reading: 7 s on the service's clock"
    );
    assert_eq!(
        ticks_at(frequency, pairing, Instant::from_micros(1_000_000)),
        Some(50_000_000),
        "the pairing's own instant is its own reading"
    );
}
