#![doc = include_str!("../README.md")]
//! Translation between the MIDI 1.0 and MIDI 2.0 protocols.
//!
//! `Voice2::from(voice1)` turns a MIDI 1.0 channel voice message into the MIDI
//! 2.0 message that means the same, so a consumer matches
//! [`Voice2`](tutti_ump::Voice2) once. It is pure: no state, no allocation, no
//! clock. The group and channel belong to the packet's
//! [`Address`](tutti_ump::Address), which the caller keeps unchanged. The
//! conversions are `From` and `TryFrom` on the voice types and methods on
//! [`Message`](tutti_ump::Message) and [`Ump`](tutti_ump::Ump), all in
//! `tutti-ump`.
//!
//! [`Midi2Translator`] is the stateful rest of the translation to MIDI 2.0
//! (M2-104 Appendix D.3): RPN and NRPN runs into Registered and Assignable
//! Controllers, and Bank Select onto the next Program Change, per group and
//! channel. An input edge runs it once, so what follows carries MIDI 2.0
//! channel voice messages. It calls `Voice2::from` for every message that needs
//! no state.
//!
//! [`Midi1Translator`] is its inverse (M2-104 Appendix D.2), per group and channel:
//! a Registered or Assignable Controller as its four Control Changes, and a
//! Program Change with a bank as Bank Select MSB and LSB then the Program
//! Change, every time. An output edge that speaks MIDI 1.0 holds one.
//!
//! [`channel_voice`] is what an instrument reads a packet with: the channel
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
//! ([`sample_dump`]), Notation Information ([`notation`]) and MIDI Time Code cueing
//! ([`mtc_cueing`])). A Machine Control response, which only a device sends,
//! is read as [`UniversalRead::MachineControlResponse`]: its
//! [`MmcInfoField`](machine_control::MmcInfoField)s and the device they are from. [`UniversalReader`] is an
//! instrument's edge for it: a Group's UMPs in, the messages addressed to the
//! instrument ([`SysexDeviceId`], or the all-call) out.
//!
//! ```
//! use tutti_ump::{NoteNumber, U7, Voice1, Voice2};
//!
//! let note = NoteNumber::new(60).unwrap();
//! let on = Voice1::NoteOn { note, velocity: U7::new(64).unwrap() };
//! // 7-bit centre 0x40 is 16-bit centre 0x8000 (M2-115 section 3).
//! let Voice2::NoteOn { velocity, .. } = Voice2::try_from(on).unwrap() else { unreachable!() };
//! assert_eq!(velocity.get(), 0x8000);
//! ```
//!
//! [`NoteVelocity::to_u7`](tutti_ump::NoteVelocity::to_u7),
//! [`ControlValue::to_u7`](tutti_ump::ControlValue::to_u7) and
//! [`BendValue::to_u14`](tutti_ump::BendValue::to_u14) go the other way for a
//! consumer that has MIDI 1.0 resolution only (M2-115 section 3.4): the top
//! bits, as a right shift. Translating to MIDI 2.0 then back returns every
//! 7-bit and 14-bit value it started with. A consumer such as a SoundFont synth
//! works at MIDI 1.0 resolution and reads what reaches it that way.
//! One value goes up with `NoteVelocity::from`, `ControlValue::from` and
//! `BendValue::from` of a 7-bit or 14-bit one, which a MIDI 2.0 constructor such
//! as `Voice2::note_on` wants.
//!
//! Going down has three entry points; pick by what you hold and what you need.
//!
//! - [`Message::to_midi1_bytes`](tutti_ump::Message::to_midi1_bytes) for one
//!   stateless [`Message`](tutti_ump::Message) to the bytes of the wire, a Program Change
//!   with a bank as its three messages.
//! - `ExtremeValues::translate` for one [`Voice2`](tutti_ump::Voice2) to its
//!   [`Voice1`](tutti_ump::Voice1), when you already hold the voice message.
//! - [`Midi1Translator`] for a stream of packets that must keep Registered and
//!   Assignable Controllers and Bank Select: it is the only one with state,
//!   and the only one that does not refuse them.
//!
//! A bend as a position on `-1..=1` is
//! [`BendValue::bipolar`](tutti_ump::BendValue::bipolar) and its inverse
//! [`BendValue::from_bipolar`](tutti_ump::BendValue::from_bipolar); a velocity
//! as a [`Velocity`](tutti_units::Velocity) is
//! [`NoteVelocity::velocity`](tutti_ump::NoteVelocity::velocity) and its inverse
//! [`NoteVelocity::from_velocity`](tutti_ump::NoteVelocity::from_velocity); a
//! controller value as a position on `0..=1` is
//! [`ControlValue::normalized`](tutti_ump::ControlValue::normalized).
//!
//! What the translation to MIDI 2.0 does and does not do:
//!
//! - **Scaling** is Min-Center-Max (M2-115 section 3): minimum, centre and
//!   maximum map to the same points at every width, and values above the
//!   centre repeat their low bits. It applies to velocity (7 to 16 bits),
//!   poly pressure, channel pressure and Control Change values (7 to 32 bits)
//!   and Pitch Bend (14 to 32 bits).
//! - **A Note On at velocity 0** is a Note Off with release velocity `0x8000`
//!   (M2-104 Appendix D.3.1). This is the one place that rule lives. A MIDI 1.0
//!   Note Off keeps its velocity, scaled, so a release velocity of 0 stays 0.
//! - **Attributes** are `None` on both notes, as D.3.1 sets them.
//! - **A Program Change** carries no bank: choosing one needs the Bank Select
//!   latched on the channel, which is state.
//! - **Control Changes stay Control Changes.** D.3.3 turns a properly formed
//!   RPN or NRPN run (CC 101/100, 99/98, 6, 38) into one Registered or
//!   Assignable Controller message, and Bank Select (CC 0 and 32) into a
//!   Program Change bank. Both need per-group, per-channel assembly, which is
//!   the [`Midi2Translator`]'s. Here those controllers become Control Changes by value like any
//!   other, so a consumer that wants RPN or NRPN data must not rely on this
//!   function for it. The 14-bit pairs (CC 1 to 31 with 33 to 63) stay two
//!   independent messages, as D.3.3 says.
//!
//! Translation runs once, at the edge where MIDI 1.0 enters or leaves. Reading
//! never translates, so a decoded
//! [`Message`](tutti_ump::Message) keeps the protocol it arrived in.
//!
//! The crate also holds the values the translation and the instruments share:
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
//! **One input type at the edge:** a packet is a [`Ump`](tutti_ump::Ump), and
//! [`Midi2Translator::translate`], [`Midi1Translator::translate`] and
//! [`channel_voice`] take `impl Into<Ump>`, so a decoded
//! [`Message`](tutti_ump::Message) goes in as it is. The stateless conversions
//! between the two protocols live in `tutti-ump` with the M2-115 scaling and the
//! Note On at velocity 0 rule, beside the types they convert.
//!
//! The crate depends on `tutti-ump` for the wire types, `tutti-units` for the
//! quantities it reads and writes (`Semitones`, `Cents`, `Bpm`, `Seconds`) and
//! `tutti-music` for the time signature. Translation allocates nothing after
//! construction. Its `serde` feature (off by default) derives serde on the
//! values a project saves, each checked as it is read back.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod address_index;
mod channel_state;
mod group_channel_index;
mod held;
mod identity;
mod inline_list;
pub mod machine_control;
mod midi1_translator;
mod midi2_translator;
mod midi_set;
mod mpe;
pub mod mtc_cueing;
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
pub use group_channel_index::GroupChannelIndex;
pub use held::{Held, HeldControllers, KeyBitset, KeyBitsetIter};
pub use identity::{name_truncated, random_instance_id};
pub use midi_set::{MidiSet, MidiSetIter, MidiSlot};
pub use midi1_translator::Midi1Translator;
pub use midi2_translator::{Midi2Translator, channel_voice};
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
    Addressed, Addressee, BadChecksum, GeneralMidiMode, Heard, IDENTITY_REQUEST, MtcTimeCode,
    QuarterFrame, QuarterFrameCycle, QuarterFramePiece, Recipient, SYSEX7_MAX_PAYLOAD,
    SysexDeviceId, UNIVERSAL_MAX_PAYLOAD, UNIVERSAL_NON_REAL_TIME, UNIVERSAL_REAL_TIME, Universal,
    UniversalPayload, UniversalRead, UniversalReader, read,
};
