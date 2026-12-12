#![doc = include_str!("../README.md")]
//! What an instrument and an edge read and write on top of `tutti-ump`: the
//! protocol-neutral reading of a packet, the MPE zone layout, the channel state, the held
//! keys and controllers and the Per-Note Management policy. The Universal System Exclusive
//! messages and MIDI Time Code are `tutti-midi-sysex`'s.
//!
//! The translation between MIDI 1.0 and MIDI 2.0 is `tutti-ump`'s: `Voice2::from(voice1)`
//! and [`Message::to_midi1_bytes`](tutti_ump::Message::to_midi1_bytes) are the stateless
//! conversions, and [`Midi2Translator`](tutti_ump::midi1::Midi2Translator) is the stateful
//! translation to MIDI 2.0 (M2-104 Appendix D.3). The group and channel belong to the
//! packet's [`Address`](tutti_ump::Address), which a caller keeps unchanged.
//!
//! [`channel_voice`](fn@channel_voice) is what an instrument reads a packet with: the channel
//! voice message it carries as a [`Voice2`](tutti_ump::Voice2), a MIDI 1.0 one
//! translated, or `None`. [`Message::to_midi2`](tutti_ump::Message::to_midi2)
//! translates a whole [`Message`](tutti_ump::Message) and passes every other
//! kind through, for an edge that forwards what it does not read (a plugin
//! host's MIDI output). [`parse_exact`](tutti_ump::midi1::parse_exact) reads the wire
//! bytes of one MIDI 1.0 message, which `to_midi2` then translates.
//!
//! The crate also holds the values the instruments share:
//! [`flex_metronome`] writes the Flex Set Metronome of a meter;
//! [`song_position`](fn@song_position) converts a beat to a Song Position
//! Pointer and [`SmpteTimecode::from_seconds`](tutti_music::SmpteTimecode::from_seconds) a time to a timecode (each
//! `None` outside its field, never clamped); and [`Mpe11Zone`], [`ProfileZone`] and [`MpeMode`] are the
//! MPE zone layout (RP-053, and the MIDI-CI MPE Profile's, M2-120), checked
//! at construction.
//!
//! [`PitchBendSensitivity`] is the 7.25 fixed-point range of RPN #00/07 (M2-104
//! section 7.4.13), and also the range of RPN #00/00, whose data is whole
//! semitones and cents ([`RegisteredData`](tutti_ump::RegisteredData), M2-104
//! section 7.4.7.1): it converts between the two.
//!
//! **One input type at the edge:** [`channel_voice`](fn@channel_voice) takes `impl Into<Ump>`, so a decoded
//! [`Message`](tutti_ump::Message) goes in as it is.
//!
//! The crate depends on `tutti-ump` for the wire types, `tutti-midi-set` for its sets,
//! `tutti-units` for the quantities it reads and writes (`Semitones`, `Cents`) and
//! `tutti-music` for the time signature. Reading and writing allocate nothing. Its `serde` feature (off by default) derives serde on the
//! values a project saves, each checked as it is read back.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod address_index;
mod channel_state;
mod channel_voice;
mod group_channel_index;
mod held;
mod identity;
mod mpe;
mod note_id;
mod note_key;
mod per_note_management;
mod sensitivity;
mod spans;
mod sysex8_stream_ids;
mod time;

pub use address_index::{address_from_index, address_index};
pub use channel_state::{ChannelEffect, ChannelMode, ChannelState, MonoChannels, StateValue};
pub use channel_voice::channel_voice;
pub use group_channel_index::GroupChannelIndex;
pub use held::{Held, HeldControllers, KeyBitset, KeyBitsetIter};
pub use identity::{name_truncated, random_instance_id};
pub use mpe::{
    ChannelResponse, ControllerSupport, Mcm, McmError, MemberCount, Mpe11Zone, Mpe11Zones,
    MpeChannels, MpeExpression, MpeFeatures, MpeLayout, MpeLayoutError, MpeMode, MpeOverlapError,
    MpeZone, MpeZoneSet, MpeZoneSpan, MpeZonesError, PitchBendSupport, ProfileZone,
    ProfileZoneError, ProfileZones,
};
pub use note_id::NoteId;
pub use note_key::{NoteKey, NoteKeyEvent, NoteKeyEventError, is_panic_controller, must_arrive};
pub use per_note_management::{PerNoteManager, PerNotePolicy};
pub use sensitivity::PitchBendSensitivity;
pub use spans::{Join, spans};
pub use sysex8_stream_ids::{Sysex8Packets, Sysex8Stream, Sysex8StreamIds};
pub use time::{flex_metronome, song_position};
