use super::*;

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

const fn at(n: u64) -> Instant {
    Instant::from_micros(n * 1_000)
}

/// An event stamped 30 ms before the clock's reading arrived 30 ms before the client's.
#[test]
fn an_event_arrived_as_long_before_the_reading_as_its_stamp_is() {
    let pairing = Pairing::new(at(10_000), Duration::from_secs(5));
    assert_eq!(
        pairing.arrival(Duration::from_secs(5) - ms(30)),
        at(10_000 - 30)
    );
    assert_eq!(pairing.arrival(Duration::from_secs(5)), at(10_000));
}

/// A stamp after the reading lands on it.
#[test]
fn a_stamp_after_the_reading_lands_on_it() {
    let pairing = Pairing::new(at(10), Duration::from_secs(5));
    assert_eq!(pairing.arrival(Duration::from_secs(5) + ms(1)), at(10));
}

/// A stamp that reaches before the client clock's origin is the reading, never below zero.
#[test]
fn a_stamp_before_the_origin_lands_on_the_reading() {
    let pairing = Pairing::new(at(100), Duration::from_secs(5));
    assert_eq!(pairing.arrival(Duration::ZERO), at(100));
}

/// `departure` inverts `arrival`: an instant 30 ms after the reading is the clock's reading
/// plus 30 ms, 30 ms before it minus 30 ms, and the clock never reads below zero.
#[test]
fn a_departure_is_the_clock_reading_at_the_instant() {
    let clock = Duration::from_secs(5);
    let pairing = Pairing::new(at(10_000), clock);
    assert_eq!(pairing.departure(at(10_030)), Some(clock + ms(30)));
    assert_eq!(pairing.departure(at(9_970)), Some(clock - ms(30)));
    assert_eq!(pairing.departure(at(10_000)), Some(clock));
    let near_zero = Pairing::new(at(10_000), ms(10));
    assert_eq!(near_zero.departure(at(9_970)), Some(Duration::ZERO));
    let stamped = clock - ms(30);
    assert_eq!(pairing.departure(pairing.arrival(stamped)), Some(stamped));
}

/// A reading past what a `Duration` holds is `None`, not a wrapped one.
#[test]
fn a_departure_past_what_a_duration_holds_is_none() {
    let pairing = Pairing::new(at(0), Duration::MAX);
    assert_eq!(pairing.departure(at(1)), None);
}

/// A pairing is taken at the midpoint of the two readings of the client's clock the other was read
/// between.
#[test]
fn a_pairing_is_the_midpoint_of_the_readings_around_the_clock() {
    let pairing = Pairing::midpoint(at(0), at(20), Duration::from_secs(7));
    // The midpoint is 10 ms after `before`, so 1 s after `before` is 990 ms after it.
    assert_eq!(
        pairing.departure(at(1_000)),
        Some(Duration::from_secs(7) + ms(990))
    );
    assert_eq!(pairing.arrival(Duration::from_secs(7)), at(10));
}

/// Readings out of order pair at the first.
#[test]
fn readings_out_of_order_pair_at_the_first() {
    let pairing = Pairing::midpoint(at(5), at(0), Duration::from_secs(1));
    assert_eq!(pairing.arrival(Duration::from_secs(1)), at(5));
}

/// A held pairing is read again when none is held, when the event came after it, and once it is
/// older than its age; an event at or before its clock reading, inside the age, reuses it.
#[test]
fn a_pairing_is_read_again_when_missing_late_or_older_than_its_age() {
    let s = Duration::from_secs;
    let held = Arrivals {
        pairing: Some((Pairing::new(at(0), s(10)), at(0))),
        latest: None,
    };
    assert!(Arrivals::default().is_stale(s(9), at(0)));
    assert!(!held.is_stale(s(9), at(0)));
    assert!(!held.is_stale(s(10), at(1_000)));
    assert!(held.is_stale(s(10), at(1_001)));
    assert!(held.is_stale(s(11), at(0)), "an event after the pairing");
}

/// An event's instant is as long before `now` as the pairing says, however late it is read: events
/// stamped 0, 50 and 100 ms on the queue keep that spacing when they are all read long after,
/// which a read-time stamp would collapse to nothing.
#[test]
fn events_keep_the_spacing_they_were_stamped_with_when_read_late() {
    let read_at = at(10_000);
    let mut arrivals = Arrivals::default();
    let mut pairings = 0;
    let instants: Vec<Instant> = [0, 50, 100]
        .into_iter()
        .map(|stamp| {
            arrivals.at(ms(stamp), read_at, || {
                pairings += 1;
                Some(Pairing::new(read_at, ms(500)))
            })
        })
        .collect();
    assert_eq!(instants[1] - instants[0], ms(50));
    assert_eq!(instants[2] - instants[1], ms(50));
    assert_eq!(
        instants[2],
        at(9_600),
        "stamped 400 ms before the clock read"
    );
    assert_eq!(pairings, 1, "one pairing serves events inside its age");
}

/// A pairing that cannot be read places the event at `now`.
#[test]
fn an_unreadable_clock_places_an_event_at_the_read() {
    let mut arrivals = Arrivals::default();
    assert_eq!(arrivals.at(Duration::from_secs(1), at(77), || None), at(77));
}

/// Events leave the input in the order they arrived, whatever two pairings of the clocks say: an
/// event placed before the one ahead of it is put at its instant, and one placed after it keeps
/// its own.
#[test]
fn an_event_is_never_placed_before_the_one_ahead_of_it() {
    let mut arrivals = Arrivals::default();
    assert_eq!(arrivals.in_order(at(5)), at(5), "the first is as placed");
    assert_eq!(
        arrivals.in_order(at(7)),
        at(7),
        "a later one keeps its place"
    );
    assert_eq!(
        arrivals.in_order(at(6)),
        at(7),
        "one placed before the one ahead is put with it"
    );
    assert_eq!(arrivals.in_order(at(8)), at(8));
}

/// An instant is never after the reading it was placed at, even when the pairing says so.
#[test]
fn an_instant_is_never_after_the_reading() {
    let mut arrivals = Arrivals::default();
    // The pairing was taken later than the read the event is placed at.
    let placed = arrivals.at(ms(500), at(10), || Some(Pairing::new(at(20), ms(500))));
    assert_eq!(placed, at(10));
}

/// An unstamped event is at the read and is also never before the one ahead.
#[test]
fn an_unstamped_event_is_at_the_read_but_not_before_the_one_ahead() {
    let mut arrivals = Arrivals::default();
    assert_eq!(arrivals.unstamped(at(9)), at(9));
    assert_eq!(arrivals.unstamped(at(8)), at(9));
}
