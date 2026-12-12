#![doc = include_str!("../README.md")]
//! MIDI Polyphonic Expression (MPE, RP-053 / M1-100): the zone layout of an MPE
//! instrument and the MPE Configuration Message that declares it.
//!
//! MPE spreads one instrument's notes across several MIDI 1.0 channels so each
//! note gets its own pitch bend, pressure and timbre, the expression MIDI 1.0
//! otherwise only has per *channel*. A [`Mpe11Zone`] is one MPE 1.1 zone,
//! [`Mpe11Zones`] the one or two an instrument occupies, and [`MpeMode`]
//! whether MPE is in play at all. The two bend ranges the channel roles carry
//! are [`PitchBendSensitivity`]s. Every type
//! refuses what RP-053 does at its constructor, and a persisted one is read
//! back through the same check.
//!
//! A zone of either kind, MPE 1.1 or a MIDI-CI MPE Profile one (M2-120), hands out the
//! [`MpeLayout`] of its channels, and shares its [`MpeChannels`], [`MpeZoneSpan`] and
//! [`ChannelResponse`]; the Profile zone itself is `tutti-midi-profiles`'.
//!
//! These are values: the state that drives a zone from incoming MIDI (which
//! member channel holds which note) belongs to the receiver.
//!
//! [`PitchBendSensitivity`] is the 7.25 fixed-point range of RPN #00/07 (M2-104
//! section 7.4.13), and also the range of RPN #00/00, whose data is whole
//! semitones and cents ([`RegisteredData`](tutti_ump::RegisteredData), M2-104
//! section 7.4.7.1): it converts between the two.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod channels;
mod response;
mod sensitivity;
mod span;
mod zone;

pub use channels::MpeChannels;
pub use response::ChannelResponse;
pub use sensitivity::PitchBendSensitivity;
pub use span::MpeZoneSpan;
pub use zone::MpeZonesError;
pub use zone::{Mcm, MemberCount, Mpe11Zone, Mpe11Zones, MpeLayout, MpeMode, MpeZone};
pub use zone::{McmError, MpeLayoutError};
