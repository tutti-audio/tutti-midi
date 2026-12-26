//! Keep MIDI packets until it is time to send them.
//!
//! A program that plays music often knows a note before it is due. This crate has the two parts
//! needed to send it on time: a [`Clock`] that says what time it is, and a [`Schedule`] that
//! keeps packets and gives them back when their time comes. It works on the web too.
//!
//! You need it if you write your own MIDI transport (a way to carry MIDI, such as a device or a
//! network). To send to the computer's MIDI ports, `tutti-midi-os` has `send_at` already.
//!
//! A *packet* here is a [`Ump`](tutti_ump::Ump), the Universal MIDI Packet of MIDI 2.0, and a
//! time is a [`tutti_ump::Instant`], a count of microseconds.
//!
//! # Quick start
//!
//! A note to be sent one second from now:
//!
//! ```
//! use std::time::Duration;
//! use tutti_midi_time::tutti_ump::Ump;
//! use tutti_midi_time::{Clock, Schedule};
//!
//! let clock = Clock::new();
//! let mut schedule: Schedule = Schedule::new(8); // room for 8 packets
//!
//! // Middle C pressed, as a MIDI 2.0 packet.
//! let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
//! let later = clock.now() + Duration::from_secs(1);
//! schedule.push(later, (), &[note_on]).unwrap();
//!
//! // Not yet.
//! assert!(schedule.take_due(clock.now()).is_none());
//! // Your loop sleeps until `deadline`, then takes what is due and sends it.
//! assert_eq!(schedule.deadline(), Some(later));
//! assert_eq!(schedule.take_due(later).unwrap().packets, [note_on]);
//! ```
//!
//! `Clock` and `Schedule` are separate. The schedule reads no clock: you tell it the time, which
//! also makes it easy to test.
//!
//! The crate whose types appear here, [`tutti_ump`], is re-exported, so your `Cargo.toml` does
//! not have to list it.
#![forbid(unsafe_code)]

mod clock;
mod schedule;

pub use clock::Clock;
pub use schedule::{Entry, Schedule};

/// The MIDI packets and the [`Instant`](tutti_ump::Instant) this crate's times are, re-exported.
pub use tutti_ump;

// The README's examples are compiled as tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
