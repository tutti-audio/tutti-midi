use std::sync::Arc;

use super::*;

/// A waiter ends at its bound with nothing, and wakes with the value when it is given.
#[test]
fn a_waiter_wakes_when_the_value_is_given() {
    let latch = Arc::new(Latch::<u8>::default());
    assert_eq!(
        latch.wait(Duration::from_millis(1)),
        None,
        "no value: the wait ends at its bound"
    );
    let waiter = {
        let latch = Arc::clone(&latch);
        std::thread::spawn(move || latch.wait(Duration::from_secs(30)))
    };
    latch.set(7);
    assert_eq!(waiter.join().unwrap(), Some(7));
    assert_eq!(
        latch.wait(Duration::ZERO),
        Some(7),
        "a value given stays given"
    );
}

/// The first value is the answer: a later one changes nothing.
#[test]
fn the_first_value_stays() {
    let latch = Latch::<u8>::default();
    latch.set(1);
    latch.set(2);
    assert_eq!(latch.wait(Duration::ZERO), Some(1));
}
