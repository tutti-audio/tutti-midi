//! Connections over a MIDI system that the test plays.
//!
//! A wait is for an event, with a bound that only guards a hang. Where a test looks at the time, a
//! slow machine does not make it fail unless it stops for most of a second.
#![cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]

mod input;
mod output;
mod system;

use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// A bound that only guards a hang.
const HANG_GUARD: Duration = Duration::from_secs(30);

#[track_caller]
fn assert_silent<E: std::fmt::Debug>(events: &Receiver<E>) {
    let event = events.recv_timeout(Duration::from_millis(50));
    assert!(event.is_err(), "{event:?}");
}

#[track_caller]
fn wait_until(is_done: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_done() {
        assert!(start.elapsed() < HANG_GUARD, "it takes too long");
        std::thread::sleep(Duration::from_millis(1));
    }
}
