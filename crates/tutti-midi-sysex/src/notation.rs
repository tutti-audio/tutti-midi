//! Notation Information (M1 pp.54 to 56): Universal Real Time System Exclusive sub-ID#1 `03`,
//! the musical structure of a performance in real time: the Bar Number (`01`) and the Time
//! Signature, immediate (`02`) and delayed (`42`).
//!
//! [`read()`](fn@crate::read) turns each into
//! [`Universal::Notation`](crate::Universal::Notation) of a [`Notation`], and
//! [`Addressed::payload`](crate::Addressed::payload) writes the bytes back.
//!
//! # The time signature
//!
//! The wire form is `ln nn dd cc bb [nn dd ...]` (M1 p.54): the data length, the numerator and
//! the denominator as a negative power of 2, the MIDI clocks in a metronome click, the notated
//! 32nd notes in a MIDI quarter note, and further `nn dd` pairs for a compound signature in one
//! bar. A pair is a [`MeterPair`]: the byte values the spec allows (`nn` and `dd` are data
//! bytes), not [`TimeSignature`]'s smaller range (a numerator of 1 to 64 over a note value of
//! 1 to 64); [`TimeSignature::try_from`] converts the pair that fits one.

mod read;
mod write;

use tutti_music::TimeSignature;
use tutti_ump::{U7, U14};
use tutti_units::Unit;

use crate::inline_list::InlineList;

pub(crate) use read::{parse, reads};

/// The most further `nn dd` pairs of a Time Signature: `ln` is a data byte, at most 127, and
/// is `4` plus two a pair (M1 p.55).
pub const MAX_ADDITIONAL_PAIRS: usize = 61;

/// A count-in bar of a [`BarNumber`]: how many bars before the last bar of the count-in, `0`
/// to `8191` (M1 p.54: `01 40` is the first negative number, `00 00` the last bar).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Unit)]
#[unit(range(bits = 13))]
pub struct CountInBar(u16);

/// A bar number in the song, `1` to `8190` (M1 p.54: `01 00` to `7E 3F`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Unit)]
#[unit(range(min = 1, max = 8190))]
pub struct SongBar(u16);

/// The Bar Number: where the next MIDI clock stands in the song (M1 p.54). The 14-bit field
/// `aa aa`, LSB first, is read as a two's complement number: the most negative one means not
/// running, the negative ones count the bars in, `0` is the last bar of the count-in, the
/// positive ones number the bars of the song, and the largest means running at an unknown bar
/// (or past bar 8K).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BarNumber {
    /// `00 40`: not running.
    NotRunning,
    /// `01 40` to `00 00`: a count-in bar, the last one being `00 00`.
    CountIn(CountInBar),
    /// `01 00` to `7E 3F`: bar `n` of the song.
    Song(SongBar),
    /// `7F 3F`: running, the bar number unknown.
    Unknown,
}

impl BarNumber {
    /// The 14-bit field.
    #[must_use]
    pub fn raw(self) -> U14 {
        match self {
            Self::NotRunning => U14::masked(0x2000),
            Self::CountIn(bar) => U14::masked(0u16.wrapping_sub(bar.get())),
            Self::Song(bar) => U14::masked(bar.get()),
            Self::Unknown => U14::masked(0x1FFF),
        }
    }
}

impl From<U14> for BarNumber {
    /// Every 14-bit field is a bar number.
    fn from(raw: U14) -> Self {
        let n = raw.get();
        match (n, SongBar::new(n)) {
            (0x2000, _) => Self::NotRunning,
            (_, Some(bar)) => Self::Song(bar),
            (0x1FFF, _) => Self::Unknown,
            // Zero and the negative numbers `0x2001..=0x3FFF` count the bars in: `0x4000 - n`
            // bars before the last one, which is zero.
            _ => Self::CountIn(CountInBar::masked(0x4000u16.wrapping_sub(n))),
        }
    }
}

/// One `nn dd` pair of a Time Signature: the numerator and the denominator as a negative
/// power of 2 (`dd` of 2 is a quarter note, 3 an eighth), both data bytes (M1 p.54).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct MeterPair {
    /// `nn`: the number of beats.
    pub numerator: U7,
    /// `dd`: the beat value as the exponent of 1/2.
    pub denominator: U7,
}

impl TryFrom<MeterPair> for TimeSignature {
    type Error = MeterPair;

    /// The signature of a pair whose numerator is `1` to `64` and whose denominator is `0` to
    /// `6` (a whole note to a 64th); the pair itself otherwise.
    fn try_from(pair: MeterPair) -> Result<Self, MeterPair> {
        1u32.checked_shl(u32::from(pair.denominator.get()))
            .and_then(|value| Self::from_numbers(u32::from(pair.numerator.get()), value))
            .ok_or(pair)
    }
}

impl From<TimeSignature> for MeterPair {
    /// The pair of a signature: its beats per bar and the exponent of its note value, both
    /// always data bytes.
    fn from(signature: TimeSignature) -> Self {
        Self {
            numerator: U7::masked(signature.beats_per_bar().get() as u8),
            denominator: U7::masked(signature.note_value().get().trailing_zeros() as u8),
        }
    }
}

/// When a Time Signature takes effect (M1 p.54): `02`, bit 6 clear, on receipt (or on the next
/// MIDI clock); `42`, bit 6 set, on the next Bar Number, though it may be displayed at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SignatureTiming {
    /// `02`: Time Signature (Immediate).
    Immediate,
    /// `42`: Time Signature (Delayed).
    Delayed,
}

/// A Time Signature message, `ln nn dd cc bb [nn dd ...]` (M1 pp.54 and 55): the signature of
/// the bar, the clock and 32nd note counts that go with it and the further pairs of a compound
/// signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NotationTimeSignature {
    /// Immediate or delayed.
    pub timing: SignatureTiming,
    /// `nn dd`: the time signature.
    pub meter: MeterPair,
    /// `cc`: the MIDI clocks in a metronome click.
    pub clocks_per_click: U7,
    /// `bb`: the notated 32nd notes in a MIDI quarter note (eight, usually).
    pub thirty_seconds_per_quarter: U7,
    additional: InlineList<MeterPair, MAX_ADDITIONAL_PAIRS>,
}

impl NotationTimeSignature {
    /// A time signature of one `meter`, with no further pairs.
    #[must_use]
    pub fn new(
        timing: SignatureTiming,
        meter: MeterPair,
        clocks_per_click: U7,
        thirty_seconds_per_quarter: U7,
    ) -> Self {
        Self {
            timing,
            meter,
            clocks_per_click,
            thirty_seconds_per_quarter,
            additional: InlineList::new(),
        }
    }

    /// This signature with `pair` added to the compound signature of its bar; `None` when it
    /// already has [`MAX_ADDITIONAL_PAIRS`].
    #[must_use]
    pub fn with_pair(mut self, pair: MeterPair) -> Option<Self> {
        self.additional.push(pair).then_some(self)
    }

    /// The further pairs of a compound signature, in order.
    #[must_use]
    pub fn additional(&self) -> &[MeterPair] {
        self.additional.as_slice()
    }
}

/// A Notation Information message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Notation {
    /// Bar Number (`03 01 aa aa`, M1 p.54): the next MIDI clock is the first of a bar.
    BarNumber(BarNumber),
    /// Time Signature, immediate (`03 02`) or delayed (`03 42`).
    TimeSignature(NotationTimeSignature),
}
