#![doc = include_str!("../README.md")]
//!
//! # Examples
//!
//! A schedule hands back what is due, earliest first, and nothing before its time:
//!
//! ```
//! use tutti_midi_time::{Clock, Schedule};
//! use tutti_ump::{Instant, Ump};
//!
//! let clock = Clock::new();
//! let mut schedule: Schedule = Schedule::new(8);
//! let packet = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
//! let later = Instant::from_micros(clock.now().as_micros() + 1_000_000);
//! schedule.push(later, (), &[packet]).unwrap();
//! assert!(schedule.take_due(clock.now()).is_none());
//! assert_eq!(schedule.take_due(later).unwrap().packets, [packet]);
//! ```

#![forbid(unsafe_code)]

mod clock;
mod schedule;

pub use clock::Clock;
pub use schedule::{Entry, Schedule};
