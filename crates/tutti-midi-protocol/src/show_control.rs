//! MIDI Show Control (MSC 1.1.1, RP-002/RP-014): Universal Real Time System Exclusive
//! sub-ID#1 `02`, the commands a controller sends to a controlled device and the two-phase
//! commit messages the pair exchange.
//!
//! [`read()`](fn@crate::read) turns `F0 7F <device_ID> 02 <command_format> <command> <data>
//! F7` into [`Universal::ShowControl`](crate::Universal::ShowControl) of a [`ShowControl`]:
//! the [`ShowCommandFormat`] (section 4.1) and a [`ShowCommand`] (sections 4.3 to 4.5 and
//! 5), each with its data as typed values: a [`ShowCue`] for `<Q_number> 00 <Q_list> 00
//! <Q_path>` (section 3.1), a [`ShowTime`] for the Standard Time Specification (section
//! 3.2.1), a [`ShowStatus`] for a two-phase commit status code (section 6.7).
//! [`Addressed::payload`](crate::Addressed::payload) writes the bytes back.
//!
//! # Bounds
//!
//! A Show Control message is at most 128 bytes, `F0` and `F7` included (section 2.1 note 2:
//! "The total number of bytes in a Show Control message should not exceed 128"; section 3.1:
//! the cue data "must not cause the total length of the MIDI Show Control message to exceed
//! 128 bytes"). The limit is the message's, not a field's, so what a cue may hold depends on
//! the command that carries it: a GO holds a cue of [`SHOW_CUE_MAX_BYTES`] bytes, a STANDING_BY
//! 112. [`ShowControl::new`] refuses a message past the limit with
//! [`ShowControlError::TooLong`], so every [`ShowControl`] is writable; a message read is
//! within it, or is [`UniversalRead::Malformed`](crate::UniversalRead::Malformed). A cue or a
//! field alone is held in room for the longest a command can take, [`SHOW_CUE_MAX_BYTES`].
//!
//! # The two-phase commit checksum
//!
//! The seven two-phase commit commands (`20` to `26`) carry a checksum (section 6.5) that
//! the writer computes and the reader verifies; no [`ShowCommand`] holds it. `<command_format>
//! <command> <data>` is read as an array of two-byte values, the first byte of a pair the
//! low one (the order the checksum itself is sent in, "LSB first"), with a zero appended
//! when the count is odd and the checksum's own two bytes zeroed. The values are summed,
//! overflow ignored, the `<device_ID>` is added and the sum is ANDed with `7F7F`. The text
//! does not say which byte of a pair is the high one for the sum; this crate takes the
//! checksum's own order. A message whose checksum does not hold is
//! [`UniversalRead::BadChecksum`](crate::UniversalRead::BadChecksum) with a
//! [`Checksum::TwoPhase`](crate::Checksum::TwoPhase) of each, and a receiver answers it with an
//! ABORT of status [`ShowStatus::CHECKSUM_ERROR`].
//!
//! # What is not read
//!
//! `command_format 00` and `command 00` are the reserved extension sets (sections 2.3 to
//! 2.5; none is defined), and a code the index lists leave undefined has no meaning here:
//! each is [`UniversalRead::Unrecognized`](crate::UniversalRead::Unrecognized).

mod read;
mod write;

use tutti_midi_derive::WireEnum;
use tutti_ump::{U7, U14};
use tutti_units::Unit;

use crate::inline_list::InlineList;
use crate::machine_control::{MmcCodeStatus, MmcTimeCode, MmcTimeTail};

pub(crate) use read::{parse, reads};

/// The most bytes between `F0` and `F7` of a Show Control message: 128 less the two
/// delimiters (MSC section 2.1 note 2).
pub const SHOW_CONTROL_MAX_PAYLOAD: usize = 126;

/// The most bytes of a [`ShowCue`] or [`ShowCueField`] on the wire, delimiters included: the
/// 121 data bytes a command may hold ([`SHOW_CONTROL_MAX_PAYLOAD`] less `7F <device_ID> 02
/// <command_format> <command>`), which a GO with no other data takes whole. A command with
/// data of its own before the cue holds a shorter one ([`ShowControl::new`]).
pub const SHOW_CUE_MAX_BYTES: usize = SHOW_CONTROL_MAX_PAYLOAD - 5;

/// The bytes of a Standard Time Specification.
const TIME_BYTES: usize = 5;

/// The bytes of a two-phase commit's checksum, and of its sequence number.
const SYNC_BYTES: usize = 2;

/// The command_format byte of a Show Control message: the kind of equipment a command is
/// for (MSC section 4.1). `00` is reserved for extensions and is no format here. A general
/// category is `x0` (lighting is `01`); the formats after it are the specific kinds of the
/// category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, WireEnum)]
pub enum ShowCommandFormat {
    /// `01`: Lighting (general category).
    #[wire(0x01)]
    Lighting,
    /// `02`: Moving Lights.
    #[wire(0x02)]
    MovingLights,
    /// `03`: Color Changers.
    #[wire(0x03)]
    ColorChangers,
    /// `04`: Strobes.
    #[wire(0x04)]
    Strobes,
    /// `05`: Lasers.
    #[wire(0x05)]
    Lasers,
    /// `06`: Chasers.
    #[wire(0x06)]
    Chasers,
    /// `10`: Sound (general category).
    #[wire(0x10)]
    Sound,
    /// `11`: Music.
    #[wire(0x11)]
    Music,
    /// `12`: CD Players.
    #[wire(0x12)]
    CdPlayers,
    /// `13`: EPROM Playback.
    #[wire(0x13)]
    EpromPlayback,
    /// `14`: Audio Tape Machines.
    #[wire(0x14)]
    AudioTapeMachines,
    /// `15`: Intercoms.
    #[wire(0x15)]
    Intercoms,
    /// `16`: Amplifiers.
    #[wire(0x16)]
    Amplifiers,
    /// `17`: Audio Effects Devices.
    #[wire(0x17)]
    AudioEffectsDevices,
    /// `18`: Equalizers.
    #[wire(0x18)]
    Equalizers,
    /// `20`: Machinery (general category).
    #[wire(0x20)]
    Machinery,
    /// `21`: Rigging.
    #[wire(0x21)]
    Rigging,
    /// `22`: Flys.
    #[wire(0x22)]
    Flys,
    /// `23`: Lifts.
    #[wire(0x23)]
    Lifts,
    /// `24`: Turntables.
    #[wire(0x24)]
    Turntables,
    /// `25`: Trusses.
    #[wire(0x25)]
    Trusses,
    /// `26`: Robots.
    #[wire(0x26)]
    Robots,
    /// `27`: Animation.
    #[wire(0x27)]
    Animation,
    /// `28`: Floats.
    #[wire(0x28)]
    Floats,
    /// `29`: Breakaways.
    #[wire(0x29)]
    Breakaways,
    /// `2A`: Barges.
    #[wire(0x2A)]
    Barges,
    /// `30`: Video (general category).
    #[wire(0x30)]
    Video,
    /// `31`: Video Tape Machines.
    #[wire(0x31)]
    VideoTapeMachines,
    /// `32`: Video Cassette Machines.
    #[wire(0x32)]
    VideoCassetteMachines,
    /// `33`: Video Disc Players.
    #[wire(0x33)]
    VideoDiscPlayers,
    /// `34`: Video Switchers.
    #[wire(0x34)]
    VideoSwitchers,
    /// `35`: Video Effects.
    #[wire(0x35)]
    VideoEffects,
    /// `36`: Video Character Generators.
    #[wire(0x36)]
    VideoCharacterGenerators,
    /// `37`: Video Still Stores.
    #[wire(0x37)]
    VideoStillStores,
    /// `38`: Video Monitors.
    #[wire(0x38)]
    VideoMonitors,
    /// `40`: Projection (general category).
    #[wire(0x40)]
    Projection,
    /// `41`: Film Projectors.
    #[wire(0x41)]
    FilmProjectors,
    /// `42`: Slide Projectors.
    #[wire(0x42)]
    SlideProjectors,
    /// `43`: Video Projectors.
    #[wire(0x43)]
    VideoProjectors,
    /// `44`: Dissolvers.
    #[wire(0x44)]
    Dissolvers,
    /// `45`: Shutter Controls.
    #[wire(0x45)]
    ShutterControls,
    /// `50`: Process Control (general category).
    #[wire(0x50)]
    ProcessControl,
    /// `51`: Hydraulic Oil.
    #[wire(0x51)]
    HydraulicOil,
    /// `52`: H2O.
    #[wire(0x52)]
    Water,
    /// `53`: CO2.
    #[wire(0x53)]
    CarbonDioxide,
    /// `54`: Compressed Air.
    #[wire(0x54)]
    CompressedAir,
    /// `55`: Natural Gas.
    #[wire(0x55)]
    NaturalGas,
    /// `56`: Fog.
    #[wire(0x56)]
    Fog,
    /// `57`: Smoke.
    #[wire(0x57)]
    Smoke,
    /// `58`: Cracked Haze.
    #[wire(0x58)]
    CrackedHaze,
    /// `60`: Pyro (general category).
    #[wire(0x60)]
    Pyro,
    /// `61`: Fireworks.
    #[wire(0x61)]
    Fireworks,
    /// `62`: Explosions.
    #[wire(0x62)]
    Explosions,
    /// `63`: Flame.
    #[wire(0x63)]
    Flame,
    /// `64`: Smoke pots.
    #[wire(0x64)]
    SmokePots,
    /// `7F`: All-types, a broadcast to the devices of every format.
    #[wire(0x7F)]
    AllTypes,
}

/// Why a cue field is not one (MSC section 3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum ShowCueError {
    /// A field with no characters: a number, list or path that is sent has some.
    #[error("a cue number, list or path has at least one character")]
    Empty,
    /// A byte that is no ASCII digit `0` to `9` (`30` to `39`) and no decimal point (`2E`).
    #[error("a cue number, list or path holds ASCII digits and decimal points only")]
    NotNumber,
    /// More than [`SHOW_CUE_MAX_BYTES`] bytes with the delimiters.
    #[error("a cue is at most {SHOW_CUE_MAX_BYTES} bytes with its delimiters")]
    TooLong,
    /// A path without a list: the list is required if the path is sent (section 3.1).
    #[error("a cue path is sent with a cue list")]
    PathWithoutList,
}

/// One field of a cue: a `Q_number`, `Q_list` or `Q_path`, ASCII digits `0` to `9` with the
/// decimal point `.` delineating subsections, at least one character (MSC section 3.1).
/// Two decimal points together are accepted, as the specification asks receivers to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShowCueField(InlineList<u8, SHOW_CUE_MAX_BYTES>);

impl ShowCueField {
    /// The field `text`, refused when empty, not made of digits and decimal points, or longer
    /// than [`SHOW_CUE_MAX_BYTES`].
    ///
    /// # Errors
    ///
    /// [`ShowCueError::Empty`], [`ShowCueError::NotNumber`] or [`ShowCueError::TooLong`].
    pub fn new(text: &str) -> Result<Self, ShowCueError> {
        Self::from_bytes(text.as_bytes())
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, ShowCueError> {
        if bytes.is_empty() {
            return Err(ShowCueError::Empty);
        }
        if !bytes.iter().all(|b| b.is_ascii_digit() || *b == b'.') {
            return Err(ShowCueError::NotNumber);
        }
        InlineList::from_slice(bytes)
            .map(Self)
            .ok_or(ShowCueError::TooLong)
    }

    /// The characters.
    ///
    /// # Panics
    ///
    /// Never: the bytes are ASCII digits and decimal points.
    #[must_use]
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(self.as_bytes()).expect("a cue field is ASCII")
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }
}

/// A cue as the data of a command: `<Q_number> 00 <Q_list> 00 <Q_path>` (MSC section 3.1).
/// The number is required; the list is optional, and the path is optional and only with a
/// list. A cue is at most [`SHOW_CUE_MAX_BYTES`] bytes with its delimiters, and fewer in a
/// command with data before it ([`ShowControl::new`]).
///
/// ```
/// use tutti_midi_protocol::show_control::ShowCue;
///
/// // Cue 235.6 in list 36.6 on path 59: `32 33 35 2E 36 00 33 36 2E 36 00 35 39`.
/// let cue = ShowCue::new("235.6").unwrap().with_list("36.6").unwrap().with_path("59").unwrap();
/// assert_eq!(cue.number().as_str(), "235.6");
/// assert_eq!(cue.list().map(|list| list.as_str()), Some("36.6"));
/// assert_eq!(cue.path().map(|path| path.as_str()), Some("59"));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShowCue {
    number: ShowCueField,
    list: Option<ShowCueField>,
    path: Option<ShowCueField>,
}

impl ShowCue {
    /// The cue `number` alone.
    ///
    /// # Errors
    ///
    /// The field's own: [`ShowCueError::Empty`], [`ShowCueError::NotNumber`] or
    /// [`ShowCueError::TooLong`].
    pub fn new(number: &str) -> Result<Self, ShowCueError> {
        Ok(Self {
            number: ShowCueField::new(number)?,
            list: None,
            path: None,
        })
    }

    /// This cue in the cue list `list`.
    ///
    /// # Errors
    ///
    /// The field's own, or [`ShowCueError::TooLong`] when the cue no longer fits.
    pub fn with_list(self, list: &str) -> Result<Self, ShowCueError> {
        Self::checked(Self {
            list: Some(ShowCueField::new(list)?),
            ..self
        })
    }

    /// This cue on the cue path `path`; the cue has a list already.
    ///
    /// # Errors
    ///
    /// The field's own, [`ShowCueError::PathWithoutList`] when the cue has no list, or
    /// [`ShowCueError::TooLong`] when the cue no longer fits.
    pub fn with_path(self, path: &str) -> Result<Self, ShowCueError> {
        let path = ShowCueField::new(path)?;
        if self.list.is_none() {
            return Err(ShowCueError::PathWithoutList);
        }
        Self::checked(Self {
            path: Some(path),
            ..self
        })
    }

    /// The cue of the three fields as the wire sends them, `list` and `path` empty when not
    /// sent.
    pub(crate) fn from_wire(number: &[u8], list: &[u8], path: &[u8]) -> Result<Self, ShowCueError> {
        let optional = |bytes: &[u8]| (!bytes.is_empty()).then(|| ShowCueField::from_bytes(bytes));
        let cue = Self {
            number: ShowCueField::from_bytes(number)?,
            list: optional(list).transpose()?,
            path: optional(path).transpose()?,
        };
        if cue.path.is_some() && cue.list.is_none() {
            return Err(ShowCueError::PathWithoutList);
        }
        Self::checked(cue)
    }

    fn checked(cue: Self) -> Result<Self, ShowCueError> {
        if cue.wire_len() > SHOW_CUE_MAX_BYTES {
            return Err(ShowCueError::TooLong);
        }
        Ok(cue)
    }

    /// The bytes the cue is on the wire, delimiters included.
    pub(crate) fn wire_len(&self) -> usize {
        let field = |field: &Option<ShowCueField>| field.map_or(0, |f| 1 + f.as_bytes().len());
        self.number.as_bytes().len() + field(&self.list) + field(&self.path)
    }

    /// The `Q_number`.
    #[must_use]
    pub fn number(&self) -> &ShowCueField {
        &self.number
    }

    /// The `Q_list`, if the cue names one.
    #[must_use]
    pub fn list(&self) -> Option<&ShowCueField> {
        self.list.as_ref()
    }

    /// The `Q_path`, if the cue names one.
    #[must_use]
    pub fn path(&self) -> Option<&ShowCueField> {
        self.path.as_ref()
    }
}

/// The Standard Time Specification of five bytes, `hr mn sc fr` and the subframes `ff` or
/// the status `st` (MSC section 3.2.1): the time code of RP-013 p.8 with the blank flag and
/// the "no time code" status bit left out, which the Show Control text reserves as zero.
///
/// It is an [`MmcTimeCode`]: the labels, the frame rate as the two-bit code, the colour
/// frame bit, the sign and the subframes or the [status](MmcCodeStatus).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShowTime(MmcTimeCode);

impl ShowTime {
    /// The time `code`, or `None` for a blank label or a status with the "no time code" bit
    /// (`n`), which are Machine Control's and reserved here.
    #[must_use]
    pub fn new(code: MmcTimeCode) -> Option<Self> {
        let status_n = matches!(
            code.tail,
            MmcTimeTail::Status(MmcCodeStatus {
                no_time_code: true,
                ..
            })
        );
        (!code.label.is_blank() && !status_n).then_some(Self(code))
    }

    /// The time code.
    #[must_use]
    pub const fn time_code(self) -> MmcTimeCode {
        self.0
    }

    pub(crate) fn from_wire(bytes: &[u8]) -> Option<Self> {
        Self::new(MmcTimeCode::from_wire(bytes.try_into().ok()?)?)
    }

    pub(crate) fn to_wire(self) -> [u8; 5] {
        self.0.to_wire()
    }
}

/// A two-phase commit status code (MSC section 6.7): a 16-bit value whose low two bits are
/// zero, sent as the two data bytes `s1 s2` with `status = (s1 * 4) + (s2 * 512)`.
///
/// Codes `8000` and above are independent of the command format, `1000` to `7FFC` depend on
/// it and `0004` to `0FFC` on the manufacturer too; the constants are the standard ones.
///
/// ```
/// use tutti_midi_protocol::show_control::ShowStatus;
///
/// // 80 24, "not standing by", is sent as `09 40`.
/// let bytes = ShowStatus::NOT_STANDING_BY.to_bytes();
/// assert_eq!(bytes.map(|b| b.get()), [0x09, 0x40]);
/// assert_eq!(ShowStatus::from_bytes(bytes[0], bytes[1]), ShowStatus::NOT_STANDING_BY);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Unit)]
#[unit(range(what = "a status code (a multiple of 4)", valid = |raw| raw & 3 == 0))]
pub struct ShowStatus(u16);

impl ShowStatus {
    /// `00 00`: unknown or undefined error (ABORT).
    pub const UNKNOWN: Self = Self(0x0000);
    /// `80 04`: completing (CANCELLED).
    pub const COMPLETING: Self = Self(0x8004);
    /// `80 08`: paused (CANCELLED).
    pub const PAUSED: Self = Self(0x8008);
    /// `80 0C`: terminated (CANCELLED).
    pub const TERMINATED: Self = Self(0x800C);
    /// `80 10`: reversed (CANCELLED).
    pub const REVERSED: Self = Self(0x8010);
    /// `80 00`: checksum error (ABORT).
    pub const CHECKSUM_ERROR: Self = Self(0x8000);
    /// `80 20`: timeout; only a controller's internal reading, never transmitted (ABORT).
    pub const TIMEOUT: Self = Self(0x8020);
    /// `80 24`: not standing by (CANCELLED and ABORT).
    pub const NOT_STANDING_BY: Self = Self(0x8024);
    /// `80 28`: manual override initiated (ABORT), and manual override in progress
    /// (CANCELLED).
    pub const MANUAL_OVERRIDE: Self = Self(0x8028);
    /// `80 30`: manual override in progress (ABORT).
    pub const MANUAL_OVERRIDE_IN_PROGRESS: Self = Self(0x8030);
    /// `80 40`: deadman interlock not established (ABORT).
    pub const DEADMAN_INTERLOCK_NOT_ESTABLISHED: Self = Self(0x8040);
    /// `80 44`: required safety interlock not established (ABORT).
    pub const SAFETY_INTERLOCK_NOT_ESTABLISHED: Self = Self(0x8044);
    /// `80 50`: unknown `Q_number` (ABORT).
    pub const UNKNOWN_Q_NUMBER: Self = Self(0x8050);
    /// `80 54`: unknown `Q_list` (ABORT).
    pub const UNKNOWN_Q_LIST: Self = Self(0x8054);
    /// `80 58`: unknown `Q_path` (ABORT).
    pub const UNKNOWN_Q_PATH: Self = Self(0x8058);
    /// `80 5C`: too many cues active (ABORT).
    pub const TOO_MANY_CUES_ACTIVE: Self = Self(0x805C);
    /// `80 60`: cue out of sequence (ABORT).
    pub const CUE_OUT_OF_SEQUENCE: Self = Self(0x8060);
    /// `80 64`: invalid d1 cue data value (ABORT).
    pub const INVALID_D1: Self = Self(0x8064);
    /// `80 68`: invalid d2 cue data value (ABORT).
    pub const INVALID_D2: Self = Self(0x8068);
    /// `80 6C`: invalid d3 cue data value (ABORT).
    pub const INVALID_D3: Self = Self(0x806C);
    /// `80 70`: invalid d4 cue data value (ABORT).
    pub const INVALID_D4: Self = Self(0x8070);
    /// `80 90`: manual cueing of playback medium required (ABORT).
    pub const MANUAL_CUEING_REQUIRED: Self = Self(0x8090);
    /// `80 A0`: power failure in controlled device subsystem (ABORT).
    pub const POWER_FAILURE: Self = Self(0x80A0);
    /// `80 B0`: reading new show cues from disk (ABORT).
    pub const READING_NEW_CUES: Self = Self(0x80B0);

    /// The status of the data bytes `s1 s2`: `(s1 * 4) + (s2 * 512)`.
    #[must_use]
    pub const fn from_bytes(s1: U7, s2: U7) -> Self {
        Self(s1.get() as u16 * 4 + s2.get() as u16 * 512)
    }

    /// The data bytes `s1 s2`: `(status / 4) & 7F` and `(status / 512) & 7F`.
    #[must_use]
    pub const fn to_bytes(self) -> [U7; 2] {
        [
            U7::masked((self.0 / 4) as u8),
            U7::masked((self.0 / 512) as u8),
        ]
    }
}

/// A two-phase commit checksum (MSC section 6.5): the sum `7F7F` masks, so a 16-bit value
/// whose two bytes are 7-bit, sent as them, the low one first. It is no [`U14`]: the bytes are
/// the sum's own, not a 14-bit number split in halves.
///
/// ```
/// use tutti_midi_protocol::show_control::ShowChecksum;
///
/// let checksum = ShowChecksum::new(0x4469).unwrap();
/// assert_eq!(checksum.to_bytes().map(|b| b.get()), [0x69, 0x44]);
/// assert!(ShowChecksum::new(0x4480).is_none());
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Unit)]
#[unit(range(what = "a two-phase commit checksum (two 7-bit bytes, at most 7F7F)", valid = |raw| raw & 0x8080 == 0))]
pub struct ShowChecksum(u16);

impl ShowChecksum {
    /// Where the checksum's two bytes sit in `<command_format> <command> <data>`: after the
    /// two bytes that precede the data.
    pub(crate) const AT: core::ops::Range<usize> = 2..4;

    /// The checksum of the bytes `first` (the low one) and `second`.
    #[must_use]
    pub const fn from_bytes(first: U7, second: U7) -> Self {
        Self(first.get() as u16 | (second.get() as u16) << 8)
    }

    /// The two bytes as sent: the low one first.
    #[must_use]
    pub const fn to_bytes(self) -> [U7; 2] {
        [U7::masked(self.0 as u8), U7::masked((self.0 >> 8) as u8)]
    }

    /// The checksum of `body`, the bytes `<command_format> <command> <data>` of a message to
    /// `device` (its own two checksum bytes counted as zero, whatever they hold).
    pub(crate) fn of(device: U7, body: impl IntoIterator<Item = u8>) -> Self {
        let mut bytes = body
            .into_iter()
            .enumerate()
            .map(|(at, byte)| if Self::AT.contains(&at) { 0 } else { byte });
        let mut sum = u16::from(device.get());
        while let Some(low) = bytes.next() {
            let high = bytes.next().unwrap_or(0);
            sum = sum.wrapping_add(u16::from_le_bytes([low, high]));
        }
        Self(sum & 0x7F7F)
    }
}

/// A Show Control command and its data (MSC sections 4.3 to 4.5 and 5).
///
/// A cue that the specification calls optional is an `Option<ShowCue>`: none sent is `None`,
/// and the receiver's rule for it (the next cue goes, all running transitions stop) is the
/// command's. `sequence` is the 14-bit sequence number of a two-phase commit message (section
/// 6.6; the sequence number `0` is reserved); its checksum (section 6.5) is the writer's and
/// the reader's, not a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ShowCommand {
    /// `01` GO: starts a transition or fade to a cue.
    Go(Option<ShowCue>),
    /// `02` STOP: halts the running transition of a cue, or all of them.
    Stop(Option<ShowCue>),
    /// `03` RESUME: continues the stopped transition of a cue, or all of them.
    Resume(Option<ShowCue>),
    /// `04` TIMED_GO: a transition of the given time (with subframes, type `{ff}`) to a cue.
    TimedGo {
        /// The transition time.
        time: ShowTime,
        /// The cue; none is the next one.
        cue: Option<ShowCue>,
    },
    /// `05` LOAD: places a cue into a standby position.
    Load(ShowCue),
    /// `06` SET: the value of a generic control, with the time it takes to reach it, if sent.
    Set {
        /// The generic control number (LSB first on the wire).
        control: U14,
        /// The generic control value (LSB first on the wire).
        value: U14,
        /// The time to reach the value.
        time: Option<ShowTime>,
    },
    /// `07` FIRE: triggers the macro with this number.
    Fire(U7),
    /// `08` ALL_OFF: turns every function and output off.
    AllOff,
    /// `09` RESTORE: reestablishes the status from before ALL_OFF.
    Restore,
    /// `0A` RESET: stops the show and loads its top to standby.
    Reset,
    /// `0B` GO_OFF: starts a transition of a cue to the off state.
    GoOff(Option<ShowCue>),
    /// `10` GO/JAM_CLOCK: GO, and the clock of the cue list jams to the cue's time.
    GoJamClock(Option<ShowCue>),
    /// `11` STANDBY_+: the next cue after the standby one goes to standby; the list, if sent.
    StandbyPlus(Option<ShowCueField>),
    /// `12` STANDBY_-: the previous cue goes to standby; the list, if sent.
    StandbyMinus(Option<ShowCueField>),
    /// `13` SEQUENCE_+: the next parent cue goes to standby; the list, if sent.
    SequencePlus(Option<ShowCueField>),
    /// `14` SEQUENCE_-: the previous parent cue goes to standby; the list, if sent.
    SequenceMinus(Option<ShowCueField>),
    /// `15` START_CLOCK: starts the Auto Follow clock; the list, if sent.
    StartClock(Option<ShowCueField>),
    /// `16` STOP_CLOCK: stops the clock; the list, if sent.
    StopClock(Option<ShowCueField>),
    /// `17` ZERO_CLOCK: sets the clock to `00:00:00:00.00`; the list, if sent.
    ZeroClock(Option<ShowCueField>),
    /// `18` SET_CLOCK: sets the clock to a time; the list, if sent.
    SetClock {
        /// The time.
        time: ShowTime,
        /// The cue list.
        list: Option<ShowCueField>,
    },
    /// `19` MTC_CHASE_ON: the clock follows incoming MIDI Time Code; the list, if sent.
    MtcChaseOn(Option<ShowCueField>),
    /// `1A` MTC_CHASE_OFF: the clock stops following MIDI Time Code; the list, if sent.
    MtcChaseOff(Option<ShowCueField>),
    /// `1B` OPEN_CUE_LIST: makes a cue list available.
    OpenCueList(ShowCueField),
    /// `1C` CLOSE_CUE_LIST: makes a cue list unavailable.
    CloseCueList(ShowCueField),
    /// `1D` OPEN_CUE_PATH: makes a cue path available.
    OpenCuePath(ShowCueField),
    /// `1E` CLOSE_CUE_PATH: makes a cue path unavailable.
    CloseCuePath(ShowCueField),
    /// `20` STANDBY (two-phase commit, controller to device): places the cue in a ready state.
    Standby {
        /// The sequence number.
        sequence: U14,
        /// The four cue data values `d1` to `d4` (zeros when unknown).
        data: [U7; 4],
        /// The cue.
        cue: ShowCue,
    },
    /// `21` STANDING_BY (device to controller): the cue is ready.
    StandingBy {
        /// The sequence number of the STANDBY it answers.
        sequence: U14,
        /// The most time the cue takes to execute.
        max_time: ShowTime,
        /// The cue, optionally.
        cue: Option<ShowCue>,
    },
    /// `22` GO_2PC (controller to device): starts the cue.
    Go2pc {
        /// The sequence number.
        sequence: U14,
        /// The four cue data values `d1` to `d4`, the STANDBY's.
        data: [U7; 4],
        /// The cue.
        cue: ShowCue,
    },
    /// `23` COMPLETE (device to controller): the cue has completed.
    Complete {
        /// The sequence number of the GO_2PC it answers.
        sequence: U14,
        /// The cue, optionally.
        cue: Option<ShowCue>,
    },
    /// `24` CANCEL (controller to device): the cue operation is to end.
    Cancel {
        /// The sequence number.
        sequence: U14,
        /// The cue.
        cue: ShowCue,
    },
    /// `25` CANCELLED (device to controller): the CANCEL was honored.
    Cancelled {
        /// What became of the cue.
        status: ShowStatus,
        /// The sequence number of the CANCEL it answers.
        sequence: U14,
    },
    /// `26` ABORT (device to controller): a STANDBY, GO_2PC or CANCEL failed.
    Abort {
        /// Why.
        status: ShowStatus,
        /// The sequence number of the message that failed.
        sequence: U14,
    },
}

/// A Show Control message: the equipment it is for and the command (MSC section 2.1,
/// `<command_format> <command> <data>`), at most 128 bytes with `F0` and `F7`
/// ([`new`](Self::new)). The header's recipient is the destination
/// ([`Addressed`](crate::Addressed)): `00` to `6F` individual ids, `70` to `7E` group ids and
/// `7F` the all-call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShowControl {
    format: ShowCommandFormat,
    command: ShowCommand,
}

/// Why a [`ShowControl`] is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum ShowControlError {
    /// The message is more than 128 bytes with `F0` and `F7` (section 2.1 note 2).
    #[error("a Show Control message is at most 128 bytes with F0 and F7, this one is {length}")]
    TooLong {
        /// The bytes the message takes, `F0` and `F7` included.
        length: usize,
    },
}

impl ShowControl {
    /// The bytes before a command's data: `F0 7F <device_ID> 02 <command_format> <command>` and
    /// the closing `F7`.
    const FRAMING_BYTES: usize = 7;

    /// The message of `command` for the equipment `format`.
    ///
    /// # Errors
    ///
    /// [`ShowControlError::TooLong`] when the message takes more than 128 bytes with `F0` and
    /// `F7`: a cue that fits a GO may not fit a STANDBY, which holds eight bytes before it.
    pub fn new(format: ShowCommandFormat, command: ShowCommand) -> Result<Self, ShowControlError> {
        let length = Self::FRAMING_BYTES + command.data_len();
        if length > SHOW_CONTROL_MAX_PAYLOAD + 2 {
            return Err(ShowControlError::TooLong { length });
        }
        Ok(Self { format, command })
    }

    /// The kind of equipment.
    #[must_use]
    pub const fn format(&self) -> ShowCommandFormat {
        self.format
    }

    /// The command.
    #[must_use]
    pub const fn command(&self) -> ShowCommand {
        self.command
    }
}

impl ShowCommand {
    /// Whether the command is one of the two-phase commit messages (`20` to `26`), which carry
    /// a checksum.
    const fn has_checksum(&self) -> bool {
        matches!(
            self,
            Self::Standby { .. }
                | Self::StandingBy { .. }
                | Self::Go2pc { .. }
                | Self::Complete { .. }
                | Self::Cancel { .. }
                | Self::Cancelled { .. }
                | Self::Abort { .. }
        )
    }

    /// The bytes of the command's data, after the command byte: the checksum and the
    /// sequence number of a two-phase commit message included.
    fn data_len(&self) -> usize {
        let cue = |cue: &Option<ShowCue>| cue.as_ref().map_or(0, ShowCue::wire_len);
        let list = |field: &Option<ShowCueField>| field.as_ref().map_or(0, |f| f.as_bytes().len());
        let time = |time: &Option<ShowTime>| time.map_or(0, |_| TIME_BYTES);
        match self {
            Self::Go(c)
            | Self::Stop(c)
            | Self::Resume(c)
            | Self::GoOff(c)
            | Self::GoJamClock(c) => cue(c),
            Self::TimedGo { cue: c, .. } => TIME_BYTES + cue(c),
            Self::Load(c) => c.wire_len(),
            Self::Set { time: t, .. } => 2 * SYNC_BYTES + time(t),
            Self::Fire(_) => 1,
            Self::AllOff | Self::Restore | Self::Reset => 0,
            Self::StandbyPlus(f)
            | Self::StandbyMinus(f)
            | Self::SequencePlus(f)
            | Self::SequenceMinus(f)
            | Self::StartClock(f)
            | Self::StopClock(f)
            | Self::ZeroClock(f)
            | Self::MtcChaseOn(f)
            | Self::MtcChaseOff(f) => list(f),
            Self::SetClock { list: f, .. } => TIME_BYTES + list(f),
            Self::OpenCueList(f)
            | Self::CloseCueList(f)
            | Self::OpenCuePath(f)
            | Self::CloseCuePath(f) => f.as_bytes().len(),
            Self::Standby { cue: c, .. } | Self::Go2pc { cue: c, .. } => {
                2 * SYNC_BYTES + 4 + c.wire_len()
            }
            Self::StandingBy { cue: c, .. } => 2 * SYNC_BYTES + TIME_BYTES + cue(c),
            Self::Complete { cue: c, .. } => 2 * SYNC_BYTES + cue(c),
            Self::Cancel { cue: c, .. } => 2 * SYNC_BYTES + c.wire_len(),
            Self::Cancelled { .. } | Self::Abort { .. } => 3 * SYNC_BYTES,
        }
    }
}
