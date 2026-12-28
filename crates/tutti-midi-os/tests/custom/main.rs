//! The open backend interface, with no operating system: a backend that loops what is sent back to
//! what is received, written against the public `custom` module as an outside crate writes one,
//! and the behaviour of the shared code around it: the list and its events, the queues and their
//! losses, the hook, closing and dropping, and the checks made before a backend is asked.
//!
//! No test asserts a time: a wait is for an event, with a generous bound that only guards a hang.
//!
//! It needs threads, which `wasm32-unknown-unknown` has none of.
#![cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]

mod choice;
mod input;
mod lifecycle;
mod list;
mod loopback;
mod output;
mod reentry;
#[cfg(feature = "test-system")]
mod testing;
