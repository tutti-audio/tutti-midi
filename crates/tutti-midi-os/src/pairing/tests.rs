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
            arrivals.arrival(Some(millis(stamp)), read_at, || {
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
        arrivals.arrival(Some(Duration::from_secs(1)), instant(77), || None),
        instant(77)
    );
}

/// An instant is never after the reading it was placed at, even when the pairing says so.
#[test]
fn an_instant_is_never_after_the_reading() {
    let mut arrivals = Arrivals::default();
    // The pairing was taken later than the read the event is placed at.
    let placed = arrivals.arrival(Some(millis(500)), instant(10), || {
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

/// An event the system did not stamp is when it was seen, and no clock is read for it.
#[test]
fn an_event_with_no_stamp_is_at_the_read() {
    let mut arrivals = Arrivals::default();
    let mut pairings = 0;
    let placed = arrivals.arrival(None, instant(10_000), || {
        pairings += 1;
        None
    });
    assert_eq!((placed, pairings), (instant(10_000), 0));
}

#[test]
fn a_stamp_is_that_long_after_the_start() {
    let mut port_start = PortStart::new(instant(1000));
    assert_eq!(
        port_start.arrival(millis(250), instant(1260)),
        instant(1250)
    );
}

#[test]
fn a_stamp_seen_before_it_is_due_arrives_when_it_was_seen_and_moves_the_start() {
    let mut port_start = PortStart::new(instant(1000));
    let now = instant(1100);
    assert_eq!(port_start.arrival(millis(500), now), now);
    // The next event, 100 ms after that one by the stamps, is placed from the moved start: seen
    // 100 ms later, it arrived when it was seen.
    assert_eq!(
        port_start.arrival(millis(600), instant(1200)),
        instant(1200)
    );
}

#[test]
fn a_stamp_more_than_a_second_old_moves_the_start_to_now() {
    let mut port_start = PortStart::new(instant(1000));
    let now = instant(6000);
    assert_eq!(port_start.arrival(millis(100), now), now);
    assert_eq!(
        port_start.arrival(millis(140), instant(6040)),
        instant(6040)
    );
}

/// The bound is the second itself: an event exactly that late is still placed by its stamp.
#[test]
fn a_stamp_exactly_a_second_old_is_placed_by_its_stamp() {
    let mut port_start = PortStart::new(instant(1000));
    assert_eq!(
        port_start.arrival(millis(100), instant(2100)),
        instant(1100)
    );
    assert_eq!(
        port_start.arrival(millis(100), instant(2101)),
        instant(2101)
    );
}

/// A stamp longer than the client's clock has run reaches before its origin: the event is at the
/// reading.
#[test]
fn a_stamp_before_the_clocks_origin_is_the_reading() {
    let mut port_start = PortStart::new(instant(0));
    assert_eq!(port_start.arrival(millis(5000), instant(10)), instant(10));
}

/// Arrivals of one input never run backward: stamps that keep their order, with a new start
/// between them, place no event before the one ahead.
#[test]
fn arrivals_of_one_input_never_run_backward() {
    let mut port_start = PortStart::new(instant(1000));
    let seen = [
        (50, 1060),
        (60, 1070),
        (900, 1080),
        (910, 1090),
        (920, 4000),
        (930, 4010),
    ];
    let mut last = instant(0);
    for (stamp, now) in seen {
        let placed = port_start.arrival(millis(stamp), instant(now));
        assert!(placed >= last, "{placed:?} after {last:?}");
        assert!(placed <= instant(now), "never after the read");
        last = placed;
    }
}

/// Two calls for one instant, between which the two clocks were read with an error of 1 µs each
/// way, get one reading of the system's clock.
#[test]
fn one_instant_departs_at_one_reading() {
    let mut departures = Departures::default();
    let at = instant(1_100);
    let clock = Duration::from_secs(5);
    let first = departures.departure(at, Pairing::new(Instant::from_micros(1_000_000), clock));
    assert_eq!(first, clock + millis(100));
    for (program, read) in [(1_000_201, 200), (1_000_299, 300), (1_050_000, 50_000)] {
        let read = clock + Duration::from_micros(read);
        let latest = Pairing::new(Instant::from_micros(program), read);
        assert_eq!(departures.departure(at, latest), first);
    }
}

/// A clock that stood still for a second, as across a sleep, has the pairing read again.
#[test]
fn clocks_that_have_run_apart_are_paired_again() {
    let mut departures = Departures::default();
    let clock = Duration::from_secs(5);
    departures.departure(instant(1_000), Pairing::new(instant(1_000), clock));
    let latest = Pairing::new(instant(3_000), clock + millis(1_000));
    assert_eq!(
        departures.departure(instant(3_500), latest),
        clock + millis(1_500)
    );
}

/// The system's clock has fallen 10 ms behind, so the new pairing places every instant 10 ms
/// earlier. What is for the instant of the packet before, or for one right after it, waits for that
/// packet; what is for an earlier instant, or for one far enough after it, does not.
#[test]
fn a_new_pairing_sends_nothing_before_what_was_scheduled_ahead_of_it() {
    let clock = Duration::from_secs(5);
    let mut departures = Departures::default();
    let start = departures.departure(instant(100), Pairing::new(instant(0), clock));
    assert_eq!(start, clock + millis(100));
    let behind = Pairing::new(instant(50), clock + millis(40));
    assert_eq!(departures.departure(instant(100), behind), start);
    assert_eq!(departures.departure(instant(105), behind), start);
    assert_eq!(
        departures.departure(instant(90), behind),
        clock + millis(80)
    );
    assert_eq!(
        departures.departure(instant(120), behind),
        clock + millis(110)
    );
}

/// A drift of 100 µs is kept, one of more is not.
#[test]
fn a_pairing_is_kept_up_to_the_drift() {
    let clock = Duration::from_secs(5);
    for (drift, expected) in [(100, 0), (101, 101)] {
        let mut departures = Departures::default();
        departures.departure(instant(0), Pairing::new(instant(0), clock));
        let read = clock + Duration::from_micros(drift);
        let departure = departures.departure(instant(0), Pairing::new(instant(0), read));
        assert_eq!(departure, clock + Duration::from_micros(expected));
    }
}

/// The thread was away for 20 ms while it read the clocks: that the reading is off by up to 10 ms is
/// no drift.
#[test]
fn a_slow_reading_does_not_replace_the_pairing() {
    let mut departures = Departures::default();
    let clock = Duration::from_secs(5);
    let first = departures.departure(instant(500), Pairing::new(instant(0), clock));
    // The system's clock was read right after the first of the client's.
    let slow = Pairing::midpoint(instant(100), instant(120), clock + millis(100));
    assert_eq!(departures.departure(instant(500), slow), first);
    // And the other way round: a kept pairing that was read slowly gives way to a quick one.
    let mut departures = Departures::default();
    departures.departure(instant(500), slow);
    let quick = Pairing::new(instant(200), clock + millis(200));
    assert_eq!(departures.departure(instant(500), quick), first);
}
