#![doc = include_str!("../README.md")]
//! The decisions an instrument and an edge make where the MIDI specifications leave them open,
//! as pure values over `tutti-ump`: what to release when a link breaks ([`recovery`]), how a
//! note is named inside the host ([`NoteId`]) and how a session treats MPE ([`MpeMode`]). The
//! Universal System Exclusive messages and MIDI Time Code are
//! `tutti-universal-sysex`'s, the MPE zone layout and pitch bend sensitivity `tutti-mpe`'s and the
//! MIDI-CI MPE Profile's zones and channel counts `tutti-midi-ci-profiles`'; [`MpeMode`] is the
//! session's choice among them.
//!
//! The reading of a packet as a channel voice message ([`Message::channel_voice`](tutti_ump::Message::channel_voice)),
//! the channel state ([`tutti_midi1::controller::ChannelState`]) and the translation between
//! MIDI 1.0 and MIDI 2.0 are the spec crates'.
//!
//! The crate depends on `tutti-ump` for the wire types, `tutti-midi-set` for its sets,
//! `tutti-units` for the quantities it reads and writes and Reading and writing allocate nothing. Its `serde` feature (off by default) derives serde on the
//! values a project saves, each checked as it is read back.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod mpe_mode;
mod note_id;
pub mod recovery;
#[cfg(test)]
mod testing;

pub use mpe_mode::MpeMode;
pub use note_id::NoteId;
pub use recovery::{Held, HeldControllers, NoteKey};
