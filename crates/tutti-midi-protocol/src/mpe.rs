//! The MIDI-CI MPE Profile (M2-120): a zone per enabled Profile, [`ProfileZone`] and
//! [`ProfileZones`], with the Profile's Specific Data value ([`MpeFeatures`]) and the
//! expression controllers it names ([`MpeExpression`]).
//!
//! The MPE 1.1 zone layout, the Configuration Message and the bend ranges are
//! `tutti-midi-mpe`'s.

mod expression;
mod profile;
mod profile_zone;
mod span;

pub use expression::MpeExpression;
pub use profile::{ControllerSupport, MpeFeatures, PitchBendSupport};
pub use profile_zone::{ProfileZone, ProfileZoneError, ProfileZones};
pub use span::{MpeOverlapError, MpeZoneSet};
