use super::*;

fn at(millis: u64) -> Instant {
    Instant::from_micros(millis * 1000)
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

#[test]
fn a_stamp_is_that_long_after_the_start() {
    let mut port_start = PortStart::new(at(1000));
    assert_eq!(port_start.arrival(ms(250), at(1260)), at(1250));
}

#[test]
fn a_stamp_seen_before_it_is_due_arrives_when_it_was_seen_and_moves_the_start() {
    let mut port_start = PortStart::new(at(1000));
    let now = at(1100);
    assert_eq!(port_start.arrival(ms(500), now), now);
    // The next event, 100 ms after that one by the stamps, is placed from the moved start: seen
    // 100 ms later, it arrived when it was seen.
    assert_eq!(port_start.arrival(ms(600), at(1200)), at(1200));
}

#[test]
fn a_stamp_more_than_a_second_old_moves_the_start_to_now() {
    let mut port_start = PortStart::new(at(1000));
    let now = at(6000);
    assert_eq!(port_start.arrival(ms(100), now), now);
    assert_eq!(port_start.arrival(ms(140), at(6040)), at(6040));
}

/// The bound is the second itself: an event exactly that late is still placed by its stamp.
#[test]
fn a_stamp_exactly_a_second_old_is_placed_by_its_stamp() {
    let mut port_start = PortStart::new(at(1000));
    assert_eq!(port_start.arrival(ms(100), at(2100)), at(1100));
    assert_eq!(port_start.arrival(ms(100), at(2101)), at(2101));
}

/// A stamp longer than the client's clock has run reaches before its origin: the event is at the
/// reading.
#[test]
fn a_stamp_before_the_clocks_origin_is_the_reading() {
    let mut port_start = PortStart::new(at(0));
    assert_eq!(port_start.arrival(ms(5000), at(10)), at(10));
}

/// Arrivals of one input never run backward: stamps that keep their order, with a new start
/// between them, place no event before the one ahead.
#[test]
fn arrivals_of_one_input_never_run_backward() {
    let mut port_start = PortStart::new(at(1000));
    let seen = [
        (50, 1060),
        (60, 1070),
        (900, 1080),
        (910, 1090),
        (920, 4000),
        (930, 4010),
    ];
    let mut last = at(0);
    for (stamp, now) in seen {
        let placed = port_start.arrival(ms(stamp), at(now));
        assert!(placed >= last, "{placed:?} after {last:?}");
        assert!(placed <= at(now), "never after the read");
        last = placed;
    }
}
