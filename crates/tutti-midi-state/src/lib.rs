#![doc = include_str!("../README.md")]
//! What an instrument and an edge read and write on top of `tutti-ump`: the
//! protocol-neutral reading of a packet, the channel state, the held keys and controllers and the
//! Per-Note Management policy. The Universal System Exclusive messages and MIDI Time Code are
//! `tutti-universal-sysex`'s, the MPE zone layout and pitch bend sensitivity `tutti-mpe`'s and the
//! MIDI-CI MPE Profile's zones and channel counts `tutti-midi-ci-profiles`'; [`MpeMode`] is the
//! session's choice among them.
//!
//! The translation between MIDI 1.0 and MIDI 2.0 is `tutti-ump`'s: `midi2::ChannelVoice::from(voice1)`
//! and [`Message::to_midi1`](tutti_ump::Message::to_midi1) are the stateless
//! conversions, and [`Translator`](tutti_ump::byte_stream::Translator) is the stateful
//! translation to MIDI 2.0 (M2-104 Appendix D.3). The group and channel belong to the
//! packet's [`Address`](tutti_ump::Address), which a caller keeps unchanged.
//!
//! [`channel_voice`](fn@channel_voice) is what an instrument reads a packet with: the channel
//! voice message it carries as a [`midi2::ChannelVoice`](tutti_ump::midi2::ChannelVoice), a MIDI 1.0 one
//! translated, or `None`. [`Message::to_midi2`](tutti_ump::Message::to_midi2)
//! translates a whole [`Message`](tutti_ump::Message) and passes every other
//! kind through, for an edge that forwards what it does not read (a plugin
//! host's MIDI output). [`parse_exact`](tutti_midi1::wire::parse_exact) reads the wire
//! bytes of one MIDI 1.0 message, which `to_midi2` then translates.
//!
//! **One input type at the edge:** [`channel_voice`](fn@channel_voice) takes `impl Into<Ump>`, so a decoded
//! [`Message`](tutti_ump::Message) goes in as it is.
//!
//! The crate depends on `tutti-ump` for the wire types, `tutti-midi-set` for its sets,
//! `tutti-units` for the quantities it reads and writes and Reading and writing allocate nothing. Its `serde` feature (off by default) derives serde on the
//! values a project saves, each checked as it is read back.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod channel;
mod channel_voice;
mod identity;
mod mpe_mode;
mod note;
mod spans;
mod sysex8_stream_ids;
#[cfg(test)]
mod testing;

pub use channel::{
    ChannelEffect, ChannelMode, ChannelState, GroupChannelIndex, StateValue, address_from_index,
    address_index,
};
pub use channel_voice::channel_voice;
pub use identity::random_instance_id;
pub use mpe_mode::MpeMode;
pub use note::{
    Held, HeldControllers, KeyBitset, KeyBitsetIter, NoteId, NoteKey, NoteKeyEvent,
    NoteKeyEventError, PerNoteManager, PerNotePolicy, ReleaseError, is_panic_controller,
    must_arrive,
};
pub use spans::{Continuation, spans};
pub use sysex8_stream_ids::{Sysex8Packets, Sysex8Stream, Sysex8StreamIds};
