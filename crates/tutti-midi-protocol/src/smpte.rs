//! [`MtcRate`]: the frame rate MTC's two-bit code names.
//!
//! Its own module because the code is the wire's, while the rate it names is
//! [`tutti_music::SmpteFrameRate`], which a project holds whether or not any MTC
//! is arriving.

use tutti_music::SmpteFrameRate;

/// The frame rate MTC names in its two-bit code: in the last Quarter Frame of a
/// cycle and in the hours byte of a Full Message (M1 p.53 and T-9). The
/// discriminants are the wire codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[repr(u8)]
pub enum MtcRate {
    /// Code 0: 24 frames per second.
    Fps24 = 0,
    /// Code 1: 25 frames per second.
    Fps25 = 1,
    /// Code 2: 29.97 frames per second, drop-frame (30 labels a second).
    Fps2997Df = 2,
    /// Code 3: 30 frames per second, non-drop.
    Fps30 = 3,
}

impl MtcRate {
    /// Every rate, in code order.
    pub const ALL: [Self; 4] = [Self::Fps24, Self::Fps25, Self::Fps2997Df, Self::Fps30];

    /// The rate the low two bits of `bits` name: the field is two bits wide on
    /// the wire, so the bits above it (the hours' or a piece's own) are masked
    /// off.
    #[must_use]
    pub const fn masked(bits: u8) -> Self {
        match bits & 0x03 {
            0 => Self::Fps24,
            1 => Self::Fps25,
            2 => Self::Fps2997Df,
            _ => Self::Fps30,
        }
    }

    /// The hours byte `0rrhhhhh` of `hours` at this rate (M1 p.53): the rate
    /// code over the five hour bits. This pair is the one home of the layout.
    #[must_use]
    pub const fn hours_byte(self, hours: u8) -> u8 {
        (self.code() << 5) | (hours & 0x1F)
    }

    /// The rate and the hours (0..=31 as written) of a hours byte `0rrhhhhh`:
    /// the inverse of [`hours_byte`](Self::hours_byte). Bit 7 is not read; a
    /// caller that reads a wire byte refuses it first.
    #[must_use]
    pub const fn from_hours_byte(hours_byte: u8) -> (Self, u8) {
        (Self::masked(hours_byte >> 5), hours_byte & 0x1F)
    }

    /// The two-bit code on the wire.
    #[must_use]
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// The rate as a [`SmpteFrameRate`], for a `const fn`: [`From`] is the public
    /// conversion and calls this.
    pub(crate) const fn smpte(self) -> SmpteFrameRate {
        match self {
            Self::Fps24 => SmpteFrameRate::Fps24,
            Self::Fps25 => SmpteFrameRate::Fps25,
            Self::Fps2997Df => SmpteFrameRate::Fps2997Df,
            Self::Fps30 => SmpteFrameRate::Fps30,
        }
    }

    /// The rate `rate` names, or `None` when MTC has no code for it.
    #[must_use]
    pub(crate) const fn of(rate: SmpteFrameRate) -> Option<Self> {
        match rate {
            SmpteFrameRate::Fps24 => Some(Self::Fps24),
            SmpteFrameRate::Fps25 => Some(Self::Fps25),
            SmpteFrameRate::Fps2997Df => Some(Self::Fps2997Df),
            SmpteFrameRate::Fps30 => Some(Self::Fps30),
            _ => None,
        }
    }
}

impl From<MtcRate> for SmpteFrameRate {
    fn from(rate: MtcRate) -> Self {
        rate.smpte()
    }
}

/// A [`SmpteFrameRate`] MTC has no two-bit code for: every rate but 24, 25,
/// 29.97 drop-frame and 30 fps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[error("MTC has no rate code for {0:?}")]
pub struct NoMtcRate(pub SmpteFrameRate);

impl TryFrom<SmpteFrameRate> for MtcRate {
    type Error = NoMtcRate;

    fn try_from(rate: SmpteFrameRate) -> Result<Self, NoMtcRate> {
        Self::of(rate).ok_or(NoMtcRate(rate))
    }
}

#[cfg(test)]
mod tests;
