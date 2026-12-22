use super::*;

fn after_millis(millis: u64) -> Instant {
    Instant::from_micros(millis * 1000)
}

fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

#[test]
fn a_stamp_is_that_long_after_the_start() {
    let mut port_start = PortStart::new(after_millis(1000));
    assert_eq!(
        port_start.arrival(millis(250), after_millis(1260)),
        after_millis(1250)
    );
}

#[test]
fn a_stamp_seen_before_it_is_due_arrives_when_it_was_seen_and_moves_the_start() {
    let mut port_start = PortStart::new(after_millis(1000));
    let now = after_millis(1100);
    assert_eq!(port_start.arrival(millis(500), now), now);
    // The next event, 100 ms after that one by the stamps, is placed from the moved start: seen
    // 100 ms later, it arrived when it was seen.
    assert_eq!(
        port_start.arrival(millis(600), after_millis(1200)),
        after_millis(1200)
    );
}

#[test]
fn a_stamp_more_than_a_second_old_moves_the_start_to_now() {
    let mut port_start = PortStart::new(after_millis(1000));
    let now = after_millis(6000);
    assert_eq!(port_start.arrival(millis(100), now), now);
    assert_eq!(
        port_start.arrival(millis(140), after_millis(6040)),
        after_millis(6040)
    );
}

/// The bound is the second itself: an event exactly that late is still placed by its stamp.
#[test]
fn a_stamp_exactly_a_second_old_is_placed_by_its_stamp() {
    let mut port_start = PortStart::new(after_millis(1000));
    assert_eq!(
        port_start.arrival(millis(100), after_millis(2100)),
        after_millis(1100)
    );
    assert_eq!(
        port_start.arrival(millis(100), after_millis(2101)),
        after_millis(2101)
    );
}

/// A stamp longer than the client's clock has run reaches before its origin: the event is at the
/// reading.
#[test]
fn a_stamp_before_the_clocks_origin_is_the_reading() {
    let mut port_start = PortStart::new(after_millis(0));
    assert_eq!(
        port_start.arrival(millis(5000), after_millis(10)),
        after_millis(10)
    );
}

/// Arrivals of one input never run backward: stamps that keep their order, with a new start
/// between them, place no event before the one ahead.
#[test]
fn arrivals_of_one_input_never_run_backward() {
    let mut port_start = PortStart::new(after_millis(1000));
    let seen = [
        (50, 1060),
        (60, 1070),
        (900, 1080),
        (910, 1090),
        (920, 4000),
        (930, 4010),
    ];
    let mut last = after_millis(0);
    for (stamp, now) in seen {
        let placed = port_start.arrival(millis(stamp), after_millis(now));
        assert!(placed >= last, "{placed:?} after {last:?}");
        assert!(placed <= after_millis(now), "never after the read");
        last = placed;
    }
}
