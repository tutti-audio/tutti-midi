use std::sync::Arc;

use super::*;

/// A waiter ends at its bound with nothing, and wakes with the value when it is given.
#[test]
fn a_waiter_wakes_when_the_value_is_given() {
    let one_shot = Arc::new(OneShot::<u8>::default());
    assert_eq!(
        one_shot.wait(Duration::from_millis(1)),
        None,
        "no value: the wait ends at its bound"
    );
    let waiter = {
        let one_shot = Arc::clone(&one_shot);
        std::thread::spawn(move || one_shot.wait(Duration::from_secs(30)))
    };
    one_shot.set(7);
    assert_eq!(waiter.join().unwrap(), Some(7));
    assert_eq!(
        one_shot.wait(Duration::ZERO),
        Some(7),
        "a value given stays given"
    );
}

/// The first value is the answer: a later one changes nothing.
#[test]
fn the_first_value_stays() {
    let one_shot = OneShot::<u8>::default();
    one_shot.set(1);
    one_shot.set(2);
    assert_eq!(one_shot.wait(Duration::ZERO), Some(1));
}
