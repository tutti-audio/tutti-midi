//! Connections over a MIDI system that the test plays.
//!
//! No test asserts how long something takes. A wait is for an event, with a bound that only guards
//! a hang.
#![cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]

mod input;
mod system;
