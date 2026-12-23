#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod clock;
mod schedule;

pub use clock::Clock;
pub use schedule::{Entry, Schedule};
