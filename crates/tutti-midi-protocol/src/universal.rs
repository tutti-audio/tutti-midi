//! Universal System Exclusive messages (M1 pp.34 to 57): the ones an instrument
//! or a device inquiry reads, as typed values.
//!
//! [`read()`](fn@read) turns a whole SysEx message ([`Sysex7Message`], which
//! `tutti_ump::sysex::Sysex7Assembler` hands out) into a [`UniversalRead`]. It is a pure parse of
//! one message: no state, no allocation. [`UniversalReader`] is the instrument's
//! edge: it takes every UMP of one Group, reassembles the SysEx7 packets, reads
//! the message and answers only the ones addressed to the instrument
//! ([`SysexDeviceId`]).
//!
//! # What is read
//!
//! - Identity Request and Identity Reply (the Device Inquiry, M1 p.40; the
//!   reply is a [`DeviceIdentity`]).
//! - General MIDI System On and Off (M1 p.52, `09 01` and `09 02`) and GM2 System On
//!   (GM2 section 4.9.1, `09 03`): [`GeneralMidiMode`].
//! - MIDI Show Control (MSC 1.1.1, Real Time `02`): every command format and command of
//!   its index lists, the two-phase commit messages included, as [`ShowControl`]. A two-phase
//!   commit message whose checksum does not hold is [`UniversalRead::BadChecksum`].
//! - File Dump (M1 pp.40 to 43, Non-Real Time `07`): the header, the data packet and the
//!   request, as [`FileDump`]. Its handshake is the Sample Dump Standard's. A data packet
//!   whose checksum does not hold is [`UniversalRead::BadChecksum`].
//! - The MTC User Bits (Real Time `01 02`): [`MtcUserBits`].
//! - The Sample Dump Standard (M1 pp.35 to 39, Non-Real Time `01`, `02`, `03`, `7B` to
//!   `7F`) and the Sample Dump Extensions (`05`: the loop points of M1 p.37 and CA-019's
//!   extended header, extended loop points and sample names), as [`SampleDump`]. A data
//!   packet whose checksum does not hold is [`UniversalRead::BadChecksum`].
//! - Notation Information (M1 pp.54 to 56, Real Time `03`): the Bar Number and the
//!   Time Signature, immediate and delayed, as [`Notation`].
//! - MTC Cueing (the MIDI Time Code specification, MIDI Cueing): the Set-Up messages
//!   (Non-Real Time `04`) as [`MtcSetUp`] and the Real Time cueing messages (Real Time `05`)
//!   as [`MtcCueing`].
//! - Master Volume and Master Balance (M1 p.57, `04 01` and `04 02`).
//! - Master Fine Tuning and Master Coarse Tuning (CA-025, `04 03` and `04 04`).
//! - The MTC Full Message (Real Time `01 01`, M1 p.53 and T-9): a whole SMPTE
//!   position in one message, as [`Universal::MtcFullMessage`] of an [`MtcTimeCode`].
//! - MIDI Machine Control (RP-013): Real Time `06` commands as `MmcSequence<MmcCommand>`
//!   and `07` responses as `MmcSequence<MmcInfoField>` ([`UniversalRead::MachineControlResponse`]),
//!   with every command and information field of the specification typed
//!   ([`MmcCommand`], [`MmcInfoField`]).
//! - The MIDI Tuning Standard (`08`): [`TuningMessage`], with its
//!   [frequency data](crate::TuningFrequency). A dump whose checksum does not hold is
//!   [`UniversalRead::BadChecksum`], not `Malformed`.
//!
//! Anything else Universal is [`UniversalRead::Unrecognized`] when its sub-id is not one of
//! these (a receiver ignores an ID it does not recognise, M1), and
//! [`UniversalRead::Malformed`] when its sub-id is one of these and the body is cut short or
//! has data bytes over. A manufacturer's SysEx id is [`UniversalRead::Foreign`]. None is an
//! error: a stream is never dropped for a message nobody here reads. MIDI-CI (`7E dev 0D`)
//! is Universal too and is `tutti-midi-device`'s codec; here it is `Unrecognized`.
//!
//! # The device id
//!
//! `7F` is the all-call: every device responds whatever id it is set to
//! (M1 p.40). Any other id is for
//! the device that has it. A device with no id of its own to say is
//! [`SysexDeviceId::DEFAULT`]; an instrument takes the messages addressed to it or to
//! all ([`Addressee`]). Master Volume and Balance keep the two apart, as M1
//! p.57 requires (a message on its own id and one on the All Call id are distinct).

/// The first payload byte of a Universal System Exclusive, Non-Real Time
/// message: `0x7E` (M1 p.34), and of every MIDI-CI message (M2-101 §5.2.1).
pub const UNIVERSAL_NON_REAL_TIME: u8 = 0x7E;

/// The first payload byte of a Universal System Exclusive, Real Time message:
/// `0x7F` (M1 p.34).
pub const UNIVERSAL_REAL_TIME: u8 = 0x7F;

/// The longest SysEx7 payload (the bytes between `0xF0` and `0xF7`) a host passes a
/// `Sysex7Assembler` as its `max_message` less the two delimiters: 64 KiB. It is this crate's
/// cap on one message, not a limit the spec sets (M2-104 §7.7 states no maximum); an assembler
/// drops and counts a message past its `max_message`.
pub const SYSEX7_MAX_PAYLOAD: usize = 64 * 1024;

/// The payload of an Identity Request to every device, between `F0` and `F7`
/// (M1 p.40): Universal Non-Real Time, device id `7F` (every device should
/// answer, whatever its own device id), General Information `06`, Identity
/// Request `01`.
pub const IDENTITY_REQUEST: [u8; 4] = [UNIVERSAL_NON_REAL_TIME, 0x7F, 0x06, 0x01];

pub(crate) mod read;
pub(crate) mod write;

use crate::file_dump::FileDump;
use crate::machine_control::{MmcCommand, MmcInfoField, MmcSequence};
use crate::mtc_cueing::{MtcCueing, MtcSetUp};
use crate::mtc_user_bits::MtcUserBits;
use crate::notation::Notation;
use crate::sample_dump::SampleDump;
use crate::show_control::{ShowChecksum, ShowControl};
use crate::smpte::{MtcRate, MtcRateError};
use crate::tuning::TuningMessage;
use alloc::boxed::Box;
use tutti_music::SmpteTimecode;

pub use write::{UNIVERSAL_MAX_PAYLOAD, UniversalPayload};

use tutti_ump::{MidiGroup, Step, U4, U7, U14, Ump};

use tutti_ump::stream::DeviceIdentity;

use tutti_ump::sysex::{Sysex7Assembler, Sysex7Message};
use tutti_units::{Losses, Unit};

/// A device's own Universal System Exclusive id: `00` to `7E`. `7F` is the
/// all-call (M1 p.40), which every device answers and none has as its own, so
/// [`new`](Self::new) refuses it; a message's header is a [`Recipient`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Unit)]
#[cfg_attr(feature = "serde", unit(Serde))]
#[unit(range(
    what = "a device's own id (00 to 7E, not the all-call 7F)",
    valid = |raw| raw <= 0x7E
))]
pub struct SysexDeviceId(u8);

impl SysexDeviceId {
    /// The id a device that has none set takes: `00`.
    pub const DEFAULT: Self = Self::new(0).unwrap();
}

/// Which of the eight pieces of an MTC cycle a Quarter Frame carries: `0` to
/// `7`, the three bits above its nibble (M1 p.53).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Unit)]
#[unit(range(bits = 3))]
pub struct QuarterFramePiece(u8);

/// One MTC Quarter Frame (System Common `F1`, data byte `0nnn dddd`): the piece
/// of the cycle it is and the nibble of the time code it carries (M1 p.53). Eight
/// of them in a cycle state one position ([`QuarterFrameCycle`], from [`MtcTimeCode::cycle`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QuarterFrame {
    /// Which piece of the cycle: `0` is the frames' low nibble, `7` the hours'
    /// high nibble over the rate code.
    pub piece: QuarterFramePiece,
    /// The four bits of time code it carries.
    pub nibble: U4,
}

impl QuarterFrame {
    /// Piece 0 with nibble 0.
    pub const FIRST: Self = Self {
        piece: QuarterFramePiece::masked(0),
        nibble: U4::masked(0),
    };

    /// The Quarter Frame a data byte `0nnn dddd` carries: every seven-bit value
    /// is one.
    #[must_use]
    pub const fn from_data(data: U7) -> Self {
        Self {
            piece: QuarterFramePiece::masked(data.get() >> 4),
            nibble: U4::masked(data.get()),
        }
    }

    /// The data byte of the Quarter Frame, `0nnn dddd`: the inverse of
    /// [`from_data`](Self::from_data).
    #[must_use]
    pub const fn data(self) -> U7 {
        U7::masked((self.piece.get() << 4) | self.nibble.get())
    }
}

/// The eight nibbles of one MTC cycle, indexed by piece (M1 p.53, T-9). A [`QuarterFrame`] of it takes its piece from the index, so a
/// frame never names a piece other than the nibble's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QuarterFrameCycle([U4; 8]);

impl QuarterFrameCycle {
    /// A cycle of eight zero nibbles.
    pub const ZERO: Self = Self([U4::masked(0); 8]);

    /// The cycle with the nibble of `frame` set at its piece: the step a receiver takes
    /// for each Quarter Frame it reads.
    #[must_use]
    pub const fn with(mut self, frame: QuarterFrame) -> Self {
        self.0[frame.piece.get() as usize] = frame.nibble;
        self
    }

    /// The Quarter Frame of `piece`.
    #[must_use]
    pub const fn frame(&self, piece: QuarterFramePiece) -> QuarterFrame {
        QuarterFrame {
            piece,
            nibble: self.0[piece.get() as usize],
        }
    }

    /// The eight Quarter Frames, in piece order.
    #[must_use]
    pub const fn frames(&self) -> [QuarterFrame; 8] {
        let mut frames = [QuarterFrame::FIRST; 8];
        let mut piece = 0;
        while piece < 8 {
            frames[piece] = self.frame(QuarterFramePiece::masked(piece as u8));
            piece += 1;
        }
        frames
    }
}

/// A time code at a rate that has an MTC code (24, 25, 29.97 drop-frame or 30
/// frames): the labels `hours:minutes:seconds:frames` checked against their
/// ranges, so a value of this type is a position some clock can read. It is
/// what an MTC Full Message and an MMC [`MmcTimeLabel`](crate::machine_control::MmcTimeLabel) both state.
///
/// It is a [`SmpteTimecode`] restricted to a rate with an [`MtcRate`]:
/// [`timecode`](Self::timecode) is the position, for counting frames and reading
/// seconds, and [`rate`](Self::rate) is its rate as the two-bit MTC code it
/// travels as. An MMC [`MmcTimeCode`](crate::machine_control::MmcTimeCode) is a different thing: the five-byte field of
/// RP-013, a label and its tail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(try_from = "SmpteTimecode", into = "SmpteTimecode")
)]
pub struct MtcTimeCode(SmpteTimecode);

impl TryFrom<SmpteTimecode> for MtcTimeCode {
    type Error = MtcRateError;

    /// The position of `timecode`, refused when its rate has no MTC code (MTC carries
    /// 24, 25, 29.97 drop and 30 fps only).
    fn try_from(timecode: SmpteTimecode) -> Result<Self, MtcRateError> {
        MtcRate::try_from(timecode.frame_rate()).map(|_| Self(timecode))
    }
}

impl From<MtcTimeCode> for SmpteTimecode {
    fn from(time: MtcTimeCode) -> Self {
        time.0
    }
}

impl MtcTimeCode {
    /// The position `hours:minutes:seconds:frames` at `rate`, or `None` when
    /// `frames` is not below the rate's labels per second.
    #[must_use]
    pub fn new(rate: MtcRate, hours: u8, minutes: u8, seconds: u8, frames: u8) -> Option<Self> {
        SmpteTimecode::new(hours, minutes, seconds, frames, rate.into()).map(Self)
    }

    /// The position of frame number `count` since `00:00:00:00` at `rate`
    /// ([`SmpteTimecode::from_frame_count`]); hours wrap at 24.
    #[must_use]
    pub fn from_frame_count(count: u64, rate: MtcRate) -> Self {
        Self(SmpteTimecode::from_frame_count(count, rate.into()))
    }

    /// The frame rate.
    ///
    /// # Panics
    ///
    /// Never: every constructor refuses a rate without an MTC code.
    #[must_use]
    pub fn rate(self) -> MtcRate {
        MtcRate::try_from(self.0.frame_rate())
            .expect("an MtcTimeCode holds a rate with an MTC code")
    }

    /// The time code, for counting frames and reading seconds.
    #[must_use]
    pub const fn timecode(self) -> SmpteTimecode {
        self.0
    }

    /// The hours byte `0rrhhhhh` of a Full Message and of an MMC time code: the
    /// rate code over the hours ([`MtcRate::hours_byte`]). The last two Quarter
    /// Frame nibbles are its halves.
    #[must_use]
    pub fn hours_byte(self) -> u8 {
        self.rate().hours_byte(self.0.hours())
    }

    /// The position the four bytes `hr mn sc fr` state, with `hr` as
    /// `0rrhhhhh`: the inverse of [`hours_byte`](Self::hours_byte)
    /// ([`MtcRate::from_hours_byte`]).
    #[must_use]
    pub(crate) fn from_hours_byte(hr: u8, mn: u8, sc: u8, fr: u8) -> Option<Self> {
        let (rate, hours) = MtcRate::from_hours_byte(hr);
        Self::new(rate, hours, mn, sc, fr)
    }

    /// The eight Quarter Frames that state this position, as a cycle (M1 p.53, T-9): the
    /// pieces in order are the frames low and high, seconds low and high, minutes low and
    /// high, and the hours byte low and high.
    #[must_use]
    pub fn cycle(self) -> QuarterFrameCycle {
        let (m, s, f) = (self.0.minutes(), self.0.seconds(), self.0.frames());
        let hr = self.hours_byte();
        QuarterFrameCycle(
            [
                f & 0x0F,
                f >> 4,
                s & 0x0F,
                s >> 4,
                m & 0x0F,
                m >> 4,
                hr & 0x0F,
                hr >> 4,
            ]
            .map(U4::masked),
        )
    }

    /// The position a completed cycle states, the inverse of [`cycle`](Self::cycle). The
    /// bits the spec reserves are not read: the top bits of each field, and the top bit of
    /// the last piece above its rate code. `None` for a position no clock reads (hour 24,
    /// frame 31).
    #[must_use]
    pub fn from_cycle(cycle: QuarterFrameCycle) -> Option<Self> {
        let n = &cycle.0;
        let frames = n[0].get() | ((n[1].get() & 0x01) << 4);
        let seconds = n[2].get() | ((n[3].get() & 0x03) << 4);
        let minutes = n[4].get() | ((n[5].get() & 0x03) << 4);
        let hours_byte = n[6].get() | ((n[7].get() & 0x07) << 4);
        Self::from_hours_byte(hours_byte, minutes, seconds, frames)
    }
}

/// Who a Universal message's header names: every device (`7F`) or one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Recipient {
    /// The all-call, `7F` (M1 p.40).
    AllCall,
    /// The device with this id.
    Device(SysexDeviceId),
}

impl Recipient {
    /// The Device ID byte a message to this recipient carries: `7F` for the
    /// all-call.
    #[must_use]
    pub const fn device_byte(self) -> U7 {
        match self {
            Self::AllCall => U7::MAX,
            Self::Device(device) => U7::masked(device.get()),
        }
    }
}

impl From<U7> for Recipient {
    /// The recipient a header byte names: `7F` is the all-call.
    fn from(id: U7) -> Self {
        match SysexDeviceId::new(id.get()) {
            Some(device) => Self::Device(device),
            None => Self::AllCall,
        }
    }
}

/// General MIDI System On or Off: the Universal Non-Real Time General MIDI messages
/// (sub-ID#1 `09`; M1 p.52 for Level 1, GM2 section 4.9 for Level 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GeneralMidiMode {
    /// `09 01`, GM1 System On (M1 p.52; GM2 section 4.9.2): the device goes to General
    /// MIDI System Level 1's initial status.
    On,
    /// `09 02`, GM System Off (M1 p.52; GM2 section 4.9.3): a device with another
    /// initialized mode returns to it; a device that is exclusively GM ignores it.
    Off,
    /// `09 03`, GM2 System On (GM2 section 4.9.1): the device goes to General MIDI System
    /// Level 2's initial status.
    Level2On,
}

/// A Universal message an app sends and a receiver reads: every variant has a
/// payload ([`Addressed::payload`]). Fields are the wire's values, in the type
/// that holds them; what a value means (a curve, a displacement) is the
/// consumer's.
///
/// What a receiver hears and no sender names is a [`UniversalRead`] of its own:
/// a Machine Control Response and a truncated Machine Control command.
// Copy, and read on the audio thread: boxing the table or the changes would allocate there.
#[allow(clippy::large_enum_variant)]
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Universal {
    /// Identity Request (`06 01`, M1 p.40).
    IdentityRequest,
    /// Identity Reply (`06 02`, M1 p.40).
    IdentityReply(DeviceIdentity),
    /// General MIDI System On or Off (`09`, M1 p.52).
    GeneralMidi(GeneralMidiMode),
    /// Master Volume (`04 01`, M1 p.57): 14 bits, `0` is off.
    MasterVolume(U14),
    /// Master Balance (`04 02`, M1 p.57): 14 bits, `0` is hard left and
    /// `0x3FFF` hard right.
    MasterBalance(U14),
    /// Master Fine Tuning (`04 03`, CA-025): 14 bits, `0x2000` is A440 and a
    /// step is 100/8192 cents.
    MasterFineTuning(U14),
    /// Master Coarse Tuning (`04 04`, CA-025): the MSB, `0x40` is A440 and a
    /// step is a semitone.
    MasterCoarseTuning(U7),
    /// A MIDI Tuning Standard message (`08`, CA-020 and CA-021).
    Tuning(TuningMessage),
    /// An MTC Full Message (Real Time `01 01`, M1 p.53 and T-9).
    MtcFullMessage(MtcTimeCode),
    /// MIDI Machine Control commands (Real Time `06`, RP-013 p.2). The
    /// header's recipient is the destination: a device, a group or all.
    MachineControl(crate::machine_control::MmcSequence<MmcCommand>),
    /// A MIDI Show Control command (Real Time `02`, MSC 1.1.1 section 2.1).
    ShowControl(ShowControl),
    /// A Sample Dump Standard message, a handshake or a Sample Dump Extension (Non-Real
    /// Time `01`, `02`, `03`, `05` and `7B` to `7F`, M1 pp.35 to 39; CA-019).
    SampleDump(SampleDump),
    /// A Notation Information message (Real Time `03`, M1 pp.54 to 56).
    Notation(Notation),
    /// An MTC Cueing Set-Up message (Non-Real Time `04`, MTC section MIDI Cueing).
    MtcSetUp(MtcSetUp),
    /// A Real Time MTC Cueing message (Real Time `05`, MTC section MIDI Cueing).
    MtcCueing(MtcCueing),
    /// A File Dump message: header, data packet or request (Non-Real Time `07`, M1 pp.40 to 43).
    FileDump(FileDump),
    /// The MTC User Bits message (Real Time `01 02`, MTC section User Bits).
    MtcUserBits(MtcUserBits),
}

/// A Universal message and who its header names.
///
/// A Machine Control Response comes from a device, so it is no `Universal` and
/// has no recipient ([`UniversalRead::MachineControlResponse`]):
///
/// ```compile_fail,E0599
/// use tutti_midi_protocol::machine_control::{MmcInfoField, MmcSequence};
/// use tutti_midi_protocol::{Addressed, Recipient, Universal};
///
/// let _ = Addressed {
///     destination: Recipient::AllCall,
///     message: Universal::MachineControlResponse(MmcSequence::<MmcInfoField>::new()),
/// };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Addressed {
    /// The recipient in the header.
    pub destination: Recipient,
    /// The message.
    pub message: Universal,
}

/// A checksum a message carries, by the rule its kind has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Checksum {
    /// The XOR of the bytes after `F0` up to the checksum, masked to seven bits: a tuning
    /// dump's (MTS), a Sample Dump or File Dump data packet's (M1 pp.37 and 42).
    Xor(U7),
    /// A Show Control two-phase commit message's: a sum of two-byte values ANDed with `7F7F`
    /// (MSC section 6.5).
    TwoPhase(ShowChecksum),
}

/// A message that failed its checksum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BadChecksum {
    /// The recipient in the header.
    pub destination: Recipient,
    /// The checksum the bytes make.
    pub expected: Checksum,
    /// The checksum the message said, of the same kind.
    pub found: Checksum,
}

/// What [`read()`](fn@read) made of one SysEx message.
// Copy, and read on the audio thread: boxing the table or the changes would allocate there.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UniversalRead {
    /// A Universal message an app can send.
    Universal(Addressed),
    /// A Machine Control Response (Real Time `07`, RP-013 p.2): the header's
    /// device ID is the source, and always a device's own. Written with
    /// [`MmcSequence::<MmcInfoField>::payload`].
    MachineControlResponse {
        /// The device that sent it.
        from: SysexDeviceId,
        /// The information fields.
        fields: MmcSequence<MmcInfoField>,
    },
    /// A Machine Control Command message that ends in a COMMAND SEGMENT whose
    /// count is more than the bytes left in the message (RP-013 p.40 b): the
    /// segment was cut short. No sender names it.
    MachineControlTruncated {
        /// Where the message was going.
        destination: Recipient,
        /// The commands before the segment, whole and not yet acted on, and
        /// none when the segment is first.
        before: MmcSequence<MmcCommand>,
    },
    /// A message whose checksum field does not hold: a tuning dump (MTS, Checksum
    /// Calculation), a Sample Dump or File Dump data packet (M1 pp.37 and 42), or a Show
    /// Control two-phase commit message (MSC section 6.5). A tuning dump's spec says nothing of
    /// what a receiver does with one; a Sample Dump or File Dump receiver sends a NAK (M1 p.39),
    /// and a Show Control device an ABORT with [`ShowStatus::CHECKSUM_ERROR`](crate::show_control::ShowStatus::CHECKSUM_ERROR). An instrument does
    /// not apply it ([`UniversalReader`] counts it, [`losses`](UniversalReader::losses)).
    BadChecksum(BadChecksum),
    /// Universal (`7E` or `7F`) with a sub-ID this crate does not read: MIDI-CI (`0D`), an MSC
    /// command format or command the specification leaves undefined and the rest. A receiver that does not recognise the
    /// ID ignores the message (M1, Universal System Exclusive), so it is no loss.
    Unrecognized,
    /// Universal (`7E` or `7F`) with a sub-ID this crate reads, whose body does not parse:
    /// cut short, with bytes after its end, or a field out of range. A message that ends
    /// before its sub-ID is malformed too.
    Malformed,
    /// Not Universal: a manufacturer's System Exclusive.
    Foreign,
}

/// Reads one whole System Exclusive message.
///
/// ```
/// use tutti_midi_protocol::{UniversalRead, Universal, read};
/// use tutti_ump::sysex::Sysex7Message;
///
/// // Master Volume, all-call, 0x3FFF (lsb first).
/// let bytes = [0xF0, 0x7F, 0x7F, 0x04, 0x01, 0x7F, 0x7F, 0xF7];
/// let UniversalRead::Universal(heard) = read(Sysex7Message::try_from(&bytes[..]).unwrap()) else { panic!() };
/// assert_eq!(heard.destination, tutti_midi_protocol::Recipient::AllCall);
/// assert!(matches!(heard.message, Universal::MasterVolume(v) if v.get() == 0x3FFF));
/// ```
#[must_use]
pub fn read(message: Sysex7Message<'_>) -> UniversalRead {
    let payload = message.payload().bytes();
    match payload.first() {
        Some(&(UNIVERSAL_NON_REAL_TIME | UNIVERSAL_REAL_TIME)) => read::parse(payload),
        _ => UniversalRead::Foreign,
    }
}

/// Who a message was addressed to, as the receiver sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Addressee {
    /// The all-call (`7F`).
    AllCall,
    /// The receiver's own id.
    Own,
}

/// A Universal message a receiver heard, and who it was addressed to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Heard {
    /// All devices, or this one.
    pub destination: Addressee,
    /// The message.
    pub message: Universal,
}

/// The longest message the reader takes in, `F0` and `F7` included: a Single
/// Note Tuning Change of 127 changes with a bank is 517 bytes, a Key-Based
/// Tuning Dump 409.
const MAX_MESSAGE: usize = 528;

// The longest message the crate writes, `F0` and `F7` around it, fits the reader's room.
const _: () = assert!(UNIVERSAL_MAX_PAYLOAD + 2 <= MAX_MESSAGE);

/// An instrument's edge for Universal System Exclusive: one Group's UMPs in,
/// the messages addressed to the instrument out.
///
/// It owns its reassembly buffer, sized once, and allocates nothing after
/// [`new`](Self::new). A message longer than it reads is dropped whole and
/// counted ([`losses`](Self::losses)), as `Sysex7Assembler` does.
#[derive(Debug)]
pub struct UniversalReader {
    group: MidiGroup,
    device: SysexDeviceId,
    assembler: Sysex7Assembler<Box<[u8]>>,
    undelivered: Losses,
}

impl UniversalReader {
    /// A reader of `group`'s System Exclusive for the device `device`.
    ///
    /// # Panics
    ///
    /// Never: one lane is within the assembler's limit.
    #[must_use]
    pub fn new(group: MidiGroup, device: SysexDeviceId) -> Self {
        Self {
            group,
            device,
            assembler: Sysex7Assembler::boxed(MAX_MESSAGE, 1, 1).expect("one lane"),
            undelivered: Losses::ZERO,
        }
    }

    /// The device id the reader answers to besides the all-call.
    #[must_use]
    pub fn device(&self) -> SysexDeviceId {
        self.device
    }

    /// Takes in one UMP. A packet of another Group is not this reader's and is
    /// skipped; every UMP of its own Group is taken, because a message of the
    /// Group that is not a Continue ends an open SysEx (M2-104 section 7.7.1).
    /// Returns the Universal message that UMP completed, if it was addressed to
    /// this device or to all: a sendable [`Universal`] message, never a Machine
    /// Control Response or a truncated command. A message it cannot deliver is counted
    /// ([`losses`](Self::losses)).
    pub fn push(&mut self, ump: Ump) -> Option<Heard> {
        if ump.group().is_some_and(|g| g != self.group) {
            return None;
        }
        self.assembler.begin_block();
        let Step::Complete(done) = self.assembler.push(ump) else {
            return None;
        };
        let message = self.assembler.message(done);
        // The Device ID of a Universal header, when the message got that far.
        let header = message
            .payload()
            .bytes()
            .get(1)
            .and_then(|&byte| U7::new(byte))
            .map(Recipient::from);
        let (recipient, message) = match read(message) {
            UniversalRead::Universal(Addressed {
                destination,
                message,
            }) => (destination, message),
            UniversalRead::BadChecksum(BadChecksum { destination, .. })
            | UniversalRead::MachineControlTruncated { destination, .. } => {
                self.lose_if_for_us(destination);
                return None;
            }
            // A message of a kind it reads that does not parse: a header that names no one
            // is counted, as it may be ours.
            UniversalRead::Malformed => {
                if header.is_none_or(|destination| self.is_for_us(destination).is_some()) {
                    self.undelivered += Losses::lost(1);
                }
                return None;
            }
            // A response comes from a device and is no one's to receive; a manufacturer's
            // message is not Universal, and a sub-ID not recognised is ignored. None is a
            // message of this reader's to deliver.
            UniversalRead::MachineControlResponse { .. }
            | UniversalRead::Unrecognized
            | UniversalRead::Foreign => return None,
        };
        let destination = self.is_for_us(recipient)?;
        Some(Heard {
            destination,
            message,
        })
    }

    /// Counts one loss when `recipient` names this reader's device.
    fn lose_if_for_us(&mut self, recipient: Recipient) {
        if self.is_for_us(recipient).is_some() {
            self.undelivered += Losses::lost(1);
        }
    }

    /// Who a header names, if it names this reader's device.
    fn is_for_us(&self, recipient: Recipient) -> Option<Addressee> {
        match recipient {
            Recipient::AllCall => Some(Addressee::AllCall),
            Recipient::Device(device) if device == self.device => Some(Addressee::Own),
            Recipient::Device(_) => None,
        }
    }

    /// What the reader did not pass on, each [lost](Losses::lost) once:
    ///
    /// - a message dropped whole by the reassembly (too long, cut by another message of
    ///   the Group, or open at a [`reset`](Self::reset));
    /// - a message that completed, is addressed to this device or to all, and is not
    ///   delivered: a dump that failed its checksum ([`UniversalRead::BadChecksum`]), a
    ///   truncated Machine Control command ([`UniversalRead::MachineControlTruncated`]), and
    ///   a Universal message of a kind the reader reads that does not parse
    ///   ([`UniversalRead::Malformed`]; one whose header is cut before its Device ID counts too).
    ///
    /// Not losses: a message addressed to another device, a Universal message whose sub-ID the
    /// reader does not read ([`UniversalRead::Unrecognized`]: MIDI-CI, File Dump, ...;
    /// a receiver ignores an ID it does not recognise), a manufacturer's System Exclusive
    /// ([`UniversalRead::Foreign`]), and a Machine Control Response
    /// ([`UniversalRead::MachineControlResponse`]). A response is a valid message a device
    /// sends to its controller, and an instrument's reader has no type to deliver one in
    /// ([`Universal`] holds only what an app sends), so it is refused by type rather than
    /// lost.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.assembler.dropped() + self.undelivered
    }

    /// Forgets an open message.
    pub fn reset(&mut self) {
        self.assembler.reset();
    }
}

impl Clone for UniversalReader {
    /// A reader of the same Group and device with nothing open: a copy of an
    /// instrument starts between messages.
    fn clone(&self) -> Self {
        Self::new(self.group, self.device)
    }
}
