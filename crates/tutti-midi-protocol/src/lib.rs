#![doc = include_str!("../README.md")]
//! What an instrument and an edge read and write on top of `tutti-ump`: the
//! protocol-neutral reading of a packet, the Universal System Exclusive messages, the
//! MIDI Time Code and tempo values, the MPE zone layout and the channel state.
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
//! [`read()`](fn@read) parses one whole System Exclusive message as a Universal one
//! ([`Universal`]: Identity Request and Reply, General MIDI 1 On and Off and General MIDI 2 On, Master
//! Volume, Balance, Fine and Coarse Tuning, MIDI Machine Control commands
//! ([`MmcCommand`](machine_control::MmcCommand)), MIDI Show Control
//! ([`show_control`]), the Sample Dump Standard with its loop point and extended messages
//! ([`sample_dump`]), File Dump ([`file_dump`]), MTC User Bits ([`mtc_user_bits`]), Notation Information ([`notation`]) and MIDI Time Code cueing
//! ([`mtc_cueing`])). A Machine Control response, which only a device sends,
//! is read as [`UniversalRead::MachineControlResponse`]: its
//! [`MmcInfoField`](machine_control::MmcInfoField)s and the device they are from. [`UniversalReader`] is an
//! instrument's edge for it: a Group's UMPs in, the messages addressed to the
//! instrument ([`SysexDeviceId`], or the all-call) out.
//!
//! The crate also holds the values the instruments share:
//! [`flex_metronome`] writes the Flex Set Metronome of a meter;
//! [`song_position`](fn@song_position) converts a beat to a Song Position
//! Pointer and [`SmpteTimecode::from_seconds`](tutti_music::SmpteTimecode::from_seconds) a time to a timecode (each
//! `None` outside its field, never clamped); [`MtcTimeCode::cycle`] gives
//! a timecode's Quarter Frame pieces; [`Mpe11Zone`], [`ProfileZone`] and [`MpeMode`] are the
//! MPE zone layout (RP-053, and the MIDI-CI MPE Profile's, M2-120), checked
//! at construction; and [`TuningMessage`] and
//! its types are the MIDI Tuning Standard's wire values.
//!
//! [`PitchBendSensitivity`] is the 7.25 fixed-point range of RPN #00/07 (M2-104
//! section 7.4.13), and also the range of RPN #00/00, whose data is whole
//! semitones and cents ([`RegisteredData`](tutti_ump::RegisteredData), M2-104
//! section 7.4.7.1): it converts between the two.
//!
//! **One input type at the edge:** [`channel_voice`](fn@channel_voice) takes `impl Into<Ump>`, so a decoded
//! [`Message`](tutti_ump::Message) goes in as it is.
//!
//! The crate depends on `tutti-ump` for the wire types, `tutti-units` for the
//! quantities it reads and writes (`Semitones`, `Cents`, `Bpm`, `Seconds`) and
//! `tutti-music` for the time signature. Reading and writing allocate nothing. Its `serde` feature (off by default) derives serde on the
//! values a project saves, each checked as it is read back.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod address_index;
mod channel_state;
mod channel_voice;
pub mod file_dump;
mod group_channel_index;
mod held;
mod identity;
mod inline_list;
pub mod machine_control;
mod midi_set;
mod mpe;
pub mod mtc_cueing;
pub mod mtc_user_bits;
pub mod notation;
mod note_id;
mod note_key;
mod per_note_management;
pub mod sample_dump;
mod sensitivity;
pub mod show_control;
mod smpte;
mod spans;
mod sysex8_stream_ids;
mod time;
mod tuning;
mod universal;

pub use address_index::{address_from_index, address_index};
pub use channel_state::{ChannelEffect, ChannelMode, ChannelState, MonoChannels, StateValue};
pub use channel_voice::channel_voice;
pub use group_channel_index::GroupChannelIndex;
pub use held::{Held, HeldControllers, KeyBitset, KeyBitsetIter};
pub use identity::{name_truncated, random_instance_id};
pub use midi_set::{MidiSet, MidiSetIter, MidiSlot};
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
pub use smpte::{MtcRate, MtcRateError};
pub use spans::{Join, spans};
pub use sysex8_stream_ids::{Sysex8Packets, Sysex8Stream, Sysex8StreamIds};
pub use time::{flex_metronome, song_position};
pub use tuning::{
    KeyChange, KeyChanges, KeyChangesError, KeyTable, KeyTableError, MAX_KEY_CHANGES,
    OctaveOffsets, Timing, TuningFrequency, TuningMessage, TuningName,
};
pub use universal::{
    Addressed, Addressee, BadChecksum, Checksum, GeneralMidiMode, Heard, IDENTITY_REQUEST,
    MtcTimeCode, QuarterFrame, QuarterFrameCycle, QuarterFramePiece, Recipient, SYSEX7_MAX_PAYLOAD,
    SysexDeviceId, UNIVERSAL_MAX_PAYLOAD, UNIVERSAL_NON_REAL_TIME, UNIVERSAL_REAL_TIME, Universal,
    UniversalPayload, UniversalRead, UniversalReader, read,
};
