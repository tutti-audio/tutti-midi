//! Per-note pitch-bend sensitivity as the MIDI 2.0 wire value.

use tutti_ump::{Pitch, RegisteredData, U7};
use tutti_units::Semitones;

/// Per-note pitch bend range as the spec's 7.25 fixed-point semitone value
/// (M2-104 §7.4.13, RPN #00/07, Sensitivity of Per-Note Pitch Bend): 7 integer
/// bits of semitones in the high word, 25 fractional bits below. This is the data of the
/// Registered Controller RPN 0/7 (the channel's own range is RPN 0/0, a different form).
/// The MPE Configuration Message (RPN 0/6) carries a member count and no bend range.
/// Modelling the range as the fixed-point value, not a bare `u8`, is what lets it
/// round-trip through UMP.
///
/// Every Q7.25 word is a sensitivity (§7.4.13.3: just under 128 semitones; the top
/// words round to 128.0 in `f32`), so the bits have no refused value: [`Pitch`] is the
/// word, and [`from_semitones`](Self::from_semitones) a whole-semitone count. There is no
/// `Default`: the MIDI 1.0 range is 2 semitones (RPN #00/00) and the MPE member range 48,
/// so each use names its constant. Serde carries the bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PitchBendSensitivity(Pitch);

impl PitchBendSensitivity {
    /// Fraction bits of the Q7.25 word (M2-104 section 7.4.13).
    const FRAC_BITS: u32 = 25;

    /// `semitones` whole semitones: the count in the Q7.25 integer field.
    const fn of_semitones(semitones: u8) -> Self {
        Self(Pitch::from_q7_25((semitones as u32) << Self::FRAC_BITS))
    }

    /// The bend range an MPE 1.1 master channel starts at, and an MPE
    /// Configuration Message resets it to: 2 semitones (M1-100 section 2.2.5).
    pub const MPE_MASTER_DEFAULT: Self = Self::of_semitones(2);

    /// The bend range an MPE 1.1 member channel starts at, and an MPE
    /// Configuration Message resets it to: the per-note default of 48 semitones
    /// (MPE spec RP-053, M1-100 section 2.2.5).
    pub const MPE_MEMBER_DEFAULT: Self = Self::of_semitones(48);

    /// The bend range a MIDI-CI MPE Profile zone starts at, for its Manager
    /// and every Member: 48 semitones (M2-120 section 3.5).
    pub const MPE_PROFILE_DEFAULT: Self = Self::of_semitones(48);

    /// A whole-semitone sensitivity (the common MPE case, e.g. 48). A seven-bit
    /// count, not `Semitones`: this is an exact integer count, and 7 integer bits is
    /// every count the word holds.
    #[must_use]
    pub const fn from_semitones(semitones: U7) -> Self {
        Self::of_semitones(semitones.get())
    }

    /// The sensitivity a Channel Pitch Bend Sensitivity message (RPN #00/00)
    /// sets: its MSB is whole semitones and its LSB cents (M2-104 section 7.4.7.1,
    /// M2-115 section 4.1). A cents field of 100 or more reads as the cents it
    /// says, and the top saturates at the largest word.
    #[must_use]
    pub const fn from_channel_data(data: RegisteredData) -> Self {
        let cents = (data.lsb().get() as u64) << Self::FRAC_BITS;
        let fraction = (cents + 50) / 100;
        let bits = ((data.msb().get() as u64) << Self::FRAC_BITS) + fraction;
        Self(Pitch::from_q7_25(if bits > u32::MAX as u64 {
            u32::MAX
        } else {
            bits as u32
        }))
    }

    /// The data of a Channel Pitch Bend Sensitivity message (RPN #00/00) that
    /// sets this sensitivity: whole semitones and cents, rounded to the nearest
    /// cent (a word within half a cent of 128 semitones saturates at 127
    /// semitones 99 cents).
    #[must_use]
    pub const fn to_channel_data(self) -> RegisteredData {
        let hundredths =
            (self.0.q7_25() as u64 * 100 + (1 << (Self::FRAC_BITS - 1))) >> Self::FRAC_BITS;
        let hundredths = if hundredths > 12_799 {
            12_799
        } else {
            hundredths
        };
        RegisteredData::new(
            U7::masked((hundredths / 100) as u8),
            U7::masked((hundredths % 100) as u8),
        )
    }

    /// The sensitivity in semitones (integer and fractional parts); the 32-bit
    /// word is exact in `f64`.
    #[inline]
    #[must_use]
    pub fn semitones(self) -> Semitones {
        Semitones::new(self.0.note_number())
    }
}

impl From<Pitch> for PitchBendSensitivity {
    /// The sensitivity of the Q7.25 word of the RPN #00/07 data field. Total: every
    /// word is in range.
    fn from(word: Pitch) -> Self {
        Self(word)
    }
}

impl From<PitchBendSensitivity> for Pitch {
    /// The Q7.25 word of the RPN #00/07 data field.
    fn from(sensitivity: PitchBendSensitivity) -> Self {
        sensitivity.0
    }
}

#[cfg(test)]
mod tests;
