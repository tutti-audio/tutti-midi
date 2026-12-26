use std::sync::Arc;
use std::sync::mpsc;

use super::*;

const fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// Windows' clock tick, 1/64 s, which a park that times out may be late by.
const TICK: Duration = Duration::from_micros(15_625);

/// With nothing scheduled the thread parks until the next look, however near, and never sleeps: a
/// wake ends it at once.
#[test]
fn with_nothing_due_it_parks_until_the_look() {
    for until_listing in [Duration::ZERO, millis(1), millis(500)] {
        assert_eq!(Pause::new(None, until_listing), Pause::Park(until_listing));
    }
}

/// A park that ends a whole tick late still ends before the packet is due.
#[test]
fn a_park_a_tick_late_is_not_past_what_is_due() {
    for due in [millis(21), millis(100), millis(10_000)] {
        let Pause::Park(park) = Pause::new(Some(due), millis(60_000)) else {
            panic!("{due:?} is far off");
        };
        assert!(park + TICK < due, "{due:?}: {park:?}");
    }
}

/// Near its time a packet is waited for by sleeps of at most a millisecond, the last one ending
/// when it is due, and one that is due now is not waited for.
#[test]
fn near_its_time_it_sleeps_in_slices_and_never_past_it() {
    assert_eq!(
        Pause::new(Some(millis(20)), millis(500)),
        Pause::Sleep(millis(1))
    );
    let rest = Duration::from_micros(300);
    assert_eq!(Pause::new(Some(rest), millis(500)), Pause::Sleep(rest));
    assert_eq!(
        Pause::new(Some(Duration::ZERO), millis(500)),
        Pause::Sleep(Duration::ZERO)
    );
}

/// Neither wait goes past the next look at the ports.
#[test]
fn a_wait_ends_at_the_look() {
    assert_eq!(
        Pause::new(Some(millis(400)), millis(30)),
        Pause::Park(millis(30))
    );
    let until_listing = Duration::from_micros(200);
    assert_eq!(
        Pause::new(Some(millis(5)), until_listing),
        Pause::Sleep(until_listing)
    );
}

/// Runs `body` on a thread of its own and waits for it to end. The bound only guards a hang.
fn finishes_on_a_thread(body: impl FnOnce() + Send + 'static) {
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || {
        body();
        done.send(()).unwrap();
    });
    ended
        .recv_timeout(Duration::from_secs(30))
        .expect("the wait ends");
}

/// Longer than the hang guard: a park of this length ends only if it is woken.
const FOREVER: Duration = Duration::from_secs(3600);

/// Code of the application on the thread that parks takes the thread's token; the wake still ends
/// the next wait.
#[test]
fn a_wake_whose_token_another_park_took_still_ends_the_wait() {
    finishes_on_a_thread(|| {
        let waker = Waker::default();
        waker.set_running(std::thread::current());
        waker.wake();
        // Returns at once, and takes the token the wake left.
        std::thread::park();
        waker.wait(Pause::Park(FOREVER));
    });
}

/// A wake that comes before the thread has noted itself has no thread to unpark.
#[test]
fn a_wake_before_the_thread_is_noted_ends_the_first_wait() {
    finishes_on_a_thread(|| {
        let waker = Waker::default();
        waker.wake();
        waker.set_running(std::thread::current());
        waker.wait(Pause::Park(FOREVER));
    });
}

/// A wake ends one wait: the one after it parks again until the next wake, which comes from another
/// thread.
#[test]
fn a_wait_after_an_answered_wake_parks_until_the_next() {
    finishes_on_a_thread(|| {
        let waker = Arc::new(Waker::default());
        waker.set_running(std::thread::current());
        waker.wake();
        waker.wait(Pause::Park(FOREVER));
        // The first wake's token is still there if its park was skipped.
        std::thread::park_timeout(Duration::ZERO);
        assert!(
            !waker.woken.load(Ordering::Relaxed),
            "the wait took the wake"
        );
        let other = {
            let waker = Arc::clone(&waker);
            std::thread::spawn(move || waker.wake())
        };
        waker.wait(Pause::Park(FOREVER));
        other.join().unwrap();
    });
}
