//! The hang guard of `block_on_within`.

use std::task::{Poll, Waker};
use std::thread;
use std::time::Duration;

use crate::block_on::block_on_within;

/// A future nothing wakes returns `None` once the guard passes.
#[test]
fn a_future_nothing_wakes_gives_up_at_the_guard() {
    let never = std::future::pending::<()>();
    assert_eq!(block_on_within(never, Duration::from_millis(10)), None);
}

/// A future that is ready resolves whatever the guard.
#[test]
fn a_ready_future_resolves_within_the_guard() {
    assert_eq!(
        block_on_within(std::future::ready(3), Duration::ZERO),
        Some(3)
    );
}

/// A future another thread wakes resolves with its output.
#[test]
fn a_future_woken_by_another_thread_resolves() {
    let (send, receive) = std::sync::mpsc::channel::<Waker>();
    let mut woken = false;
    let future = std::future::poll_fn(move |cx| {
        if woken {
            return Poll::Ready(7);
        }
        woken = true;
        send.send(cx.waker().clone()).unwrap();
        Poll::Pending
    });
    let waker = thread::spawn(move || receive.recv().unwrap().wake());
    assert_eq!(block_on_within(future, Duration::from_secs(60)), Some(7));
    waker.join().unwrap();
}
