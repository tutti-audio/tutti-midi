use super::*;

const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Windows' clock tick, 1/64 s, which a park that times out may be late by.
const TICK: Duration = Duration::from_micros(15_625);

/// With nothing scheduled the thread parks until the next look, however near, and never sleeps: a
/// wake ends it at once.
#[test]
fn with_nothing_due_it_parks_until_the_look() {
    for look in [Duration::ZERO, ms(1), ms(500)] {
        assert_eq!(Pause::new(None, look), Pause::Park(look));
    }
}

/// A park that ends a whole tick late still ends before the packet is due.
#[test]
fn a_park_a_tick_late_is_not_past_what_is_due() {
    for due in [ms(21), ms(100), ms(10_000)] {
        let Pause::Park(park) = Pause::new(Some(due), ms(60_000)) else {
            panic!("{due:?} is far off");
        };
        assert!(park + TICK < due, "{due:?}: {park:?}");
    }
}

/// Near its time a packet is waited for by sleeps of at most a millisecond, the last one ending when
/// it is due, and one that is due now is not waited for.
#[test]
fn near_its_time_it_sleeps_in_slices_and_never_past_it() {
    assert_eq!(Pause::new(Some(ms(20)), ms(500)), Pause::Sleep(ms(1)));
    let rest = Duration::from_micros(300);
    assert_eq!(Pause::new(Some(rest), ms(500)), Pause::Sleep(rest));
    assert_eq!(
        Pause::new(Some(Duration::ZERO), ms(500)),
        Pause::Sleep(Duration::ZERO)
    );
}

/// Neither wait goes past the next look at the ports.
#[test]
fn a_wait_ends_at_the_look() {
    assert_eq!(Pause::new(Some(ms(400)), ms(30)), Pause::Park(ms(30)));
    let look = Duration::from_micros(200);
    assert_eq!(Pause::new(Some(ms(5)), look), Pause::Sleep(look));
}
