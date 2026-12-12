#![doc = include_str!("../README.md")]
//! The MIDI 1.0 Universal System Exclusive family over `tutti-ump`, and nothing else.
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
//! [`MtcTimeCode::cycle`] gives a timecode's Quarter Frame pieces, and [`TuningMessage`] and
//! its types are the MIDI Tuning Standard's wire values. The [`read`](mod@read) module holds the
//! field readers the grammars share.
//!
//! The crate depends on `tutti-ump` for the wire types, `tutti-midi-set` for the MTS channel mask,
//! `tutti-units` for the quantities it reads and writes (`Semitones`, `Cents`, `Seconds`) and
//! `tutti-music` for the time signature. Reading and writing allocate nothing. Its `serde` feature (off by default) derives serde on the
//! values a project saves, each checked as it is read back.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod file_dump;
mod inline_list;
pub mod machine_control;
pub mod mtc_cueing;
pub mod mtc_user_bits;
pub mod notation;
pub mod read;
pub mod sample_dump;
pub mod show_control;
mod smpte;
mod tuning;
mod universal;

pub use smpte::{MtcRate, MtcRateError};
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
