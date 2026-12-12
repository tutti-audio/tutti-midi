//! How a zone's Member Channels take notes.

/// How a receiver's Member Channels take notes (M2-120 section 3.6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ChannelResponse {
    /// A Member Channel plays any number of notes at once.
    #[default]
    Polyphonic,
    /// A Member Channel plays one note at a time, and a new one stops the old.
    Monophonic,
}

impl ChannelResponse {
    /// The data of a Channel Response Type Notification, the one Profile
    /// Specific Data message of the Profile (M2-120 section 3.6.3): one byte.
    #[inline]
    #[must_use]
    pub const fn to_data(self) -> [u8; 1] {
        match self {
            Self::Polyphonic => [0x00],
            Self::Monophonic => [0x01],
        }
    }

    /// Reads the data of a Channel Response Type Notification, or `None` for
    /// anything but its one byte, `0x00` or `0x01`.
    #[must_use]
    pub const fn from_data(data: &[u8]) -> Option<Self> {
        match data {
            [0x00] => Some(Self::Polyphonic),
            [0x01] => Some(Self::Monophonic),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
