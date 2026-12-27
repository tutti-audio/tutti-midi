//! Connections over a MIDI system that the test plays.
//!
//! A wait is for an event, with a bound that only guards a hang. Where a test looks at the time, a
//! slow machine does not make it fail unless it stops for most of a second.
#![cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]

mod input;
mod system;
