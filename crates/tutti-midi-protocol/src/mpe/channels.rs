//! How many channels an MPE Profile zone has.

use tutti_units::Unit;

/// How many channels an MPE Profile zone has, its Manager Channel and one
/// to fifteen Member Channels: `2..=16` (M2-120 §2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Unit)]
#[cfg_attr(feature = "serde", unit(Serde))]
#[unit(range(min = 2, max = 16))]
pub struct MpeChannels(u8);
