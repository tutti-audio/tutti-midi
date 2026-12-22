use super::*;

const fn millis(n: u64) -> Duration {
    Duration::from_millis(n)
}

const fn instant(n: u64) -> Instant {
    Instant::from_micros(n * 1_000)
}

/// An event stamped 30 ms before the clock's reading arrived 30 ms before the client's.
#[test]
fn an_event_arrived_as_long_before_the_reading_as_its_stamp_is() {
    let pairing = Pairing::new(instant(10_000), Duration::from_secs(5));
    assert_eq!(
        pairing.arrival(Duration::from_secs(5) - millis(30)),
        instant(10_000 - 30)
    );
    assert_eq!(pairing.arrival(Duration::from_secs(5)), instant(10_000));
}

/// A stamp after the reading lands on it.
#[test]
fn a_stamp_after_the_reading_lands_on_it() {
    let pairing = Pairing::new(instant(10), Duration::from_secs(5));
    assert_eq!(
        pairing.arrival(Duration::from_secs(5) + millis(1)),
        instant(10)
    );
}

/// A stamp that reaches before the client clock's origin is the reading, never below zero.
#[test]
fn a_stamp_before_the_origin_lands_on_the_reading() {
    let pairing = Pairing::new(instant(100), Duration::from_secs(5));
    assert_eq!(pairing.arrival(Duration::ZERO), instant(100));
}

/// `departure` inverts `arrival`: an instant 30 ms after the reading is the clock's reading
/// plus 30 ms, 30 ms before it minus 30 ms, and the clock never reads below zero.
#[test]
fn a_departure_is_the_clock_reading_at_the_instant() {
    let clock = Duration::from_secs(5);
    let pairing = Pairing::new(instant(10_000), clock);
    assert_eq!(pairing.departure(instant(10_030)), clock + millis(30));
    assert_eq!(pairing.departure(instant(9_970)), clock - millis(30));
    assert_eq!(pairing.departure(instant(10_000)), clock);
    let near_zero = Pairing::new(instant(10_000), millis(10));
    assert_eq!(near_zero.departure(instant(9_970)), Duration::ZERO);
    let stamped = clock - millis(30);
    assert_eq!(pairing.departure(pairing.arrival(stamped)), stamped);
}

/// A reading past what a `Duration` holds saturates, never wraps.
#[test]
fn a_departure_past_what_a_duration_holds_saturates() {
    let pairing = Pairing::new(instant(0), Duration::MAX);
    assert_eq!(pairing.departure(instant(1)), Duration::MAX);
}

/// A pairing is taken at the midpoint of the two readings of the client's clock the other was read
/// between.
#[test]
fn a_pairing_is_the_midpoint_of_the_readings_around_the_clock() {
    let pairing = Pairing::midpoint(instant(0), instant(20), Duration::from_secs(7));
    // The midpoint is 10 ms after `before`, so 1 s after `before` is 990 ms after it.
    assert_eq!(
        pairing.departure(instant(1_000)),
        Duration::from_secs(7) + millis(990)
    );
    assert_eq!(pairing.arrival(Duration::from_secs(7)), instant(10));
}

/// Readings out of order pair at the first.
#[test]
fn readings_out_of_order_pair_at_the_first() {
    let pairing = Pairing::midpoint(instant(5), instant(0), Duration::from_secs(1));
    assert_eq!(pairing.arrival(Duration::from_secs(1)), instant(5));
}

/// A kept pairing is read again when none is kept, when the event came after it, and once it is
/// older than its age; an event at or before its clock reading, inside the age, reuses it.
#[test]
fn a_pairing_is_read_again_when_missing_late_or_older_than_its_age() {
    let seconds = Duration::from_secs;
    let kept = Arrivals {
        pairing: Some((Pairing::new(instant(0), seconds(10)), instant(0))),
    };
    assert!(Arrivals::default().is_stale(seconds(9), instant(0)));
    assert!(!kept.is_stale(seconds(9), instant(0)));
    assert!(!kept.is_stale(seconds(10), instant(1_000)));
    assert!(kept.is_stale(seconds(10), instant(1_001)));
    assert!(
        kept.is_stale(seconds(11), instant(0)),
        "an event after the pairing"
    );
}

/// An event's instant is as long before `now` as the pairing says, however late it is read: events
/// stamped 0, 50 and 100 ms on the queue keep that spacing when they are all read long after,
/// which a read-time stamp would collapse to nothing.
#[test]
fn events_keep_the_spacing_they_were_stamped_with_when_read_late() {
    let read_at = instant(10_000);
    let mut arrivals = Arrivals::default();
    let mut pairings = 0;
    let instants: Vec<Instant> = [0, 50, 100]
        .into_iter()
        .map(|stamp| {
            arrivals.arrival(millis(stamp), read_at, || {
                pairings += 1;
                Some(Pairing::new(read_at, millis(500)))
            })
        })
        .collect();
    assert_eq!(instants[1] - instants[0], millis(50));
    assert_eq!(instants[2] - instants[1], millis(50));
    assert_eq!(
        instants[2],
        instant(9_600),
        "stamped 400 ms before the clock read"
    );
    assert_eq!(pairings, 1, "one pairing serves events inside its age");
}

/// A pairing that cannot be read places the event at `now`.
#[test]
fn an_unreadable_clock_places_an_event_at_the_read() {
    let mut arrivals = Arrivals::default();
    assert_eq!(
        arrivals.arrival(Duration::from_secs(1), instant(77), || None),
        instant(77)
    );
}

/// An instant is never after the reading it was placed at, even when the pairing says so.
#[test]
fn an_instant_is_never_after_the_reading() {
    let mut arrivals = Arrivals::default();
    // The pairing was taken later than the read the event is placed at.
    let placed = arrivals.arrival(millis(500), instant(10), || {
        Some(Pairing::new(instant(20), millis(500)))
    });
    assert_eq!(placed, instant(10));
}

/// The operating system's clock is read between two readings of the client's, and the pairing is at
/// their midpoint; a reading that is refused leaves the client's clock read once.
#[test]
fn a_measure_reads_the_clock_around_the_other() {
    use std::cell::Cell;

    let readings = Cell::new(0);
    let now = || {
        readings.set(readings.get() + 1);
        instant(if readings.get() == 1 { 0 } else { 20 })
    };
    let pairing = Pairing::measure(now, || Duration::from_secs(7));
    assert_eq!(
        pairing,
        Pairing::midpoint(instant(0), instant(20), Duration::from_secs(7))
    );
    assert_eq!(readings.get(), 2);
    readings.set(0);
    let refused: Result<Pairing, &str> = Pairing::try_measure(now, || Err("no reading"));
    assert_eq!(refused, Err("no reading"));
    assert_eq!(readings.get(), 1);
}
