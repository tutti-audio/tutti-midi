//! The rule a device applies before it enables a Profile, supplied by the Profile's own
//! specification.
//!
//! M2-102 leaves to a Profile's specification what may be enabled alongside what already is: the
//! MPE Profile's zones share no Channel (M2-120 §3.4), for one. The Responder asks a
//! [`ProfileRule`] before it enables a Profile and takes the answer; the rules of the Profiles
//! are the crates of those Profiles'.

use std::fmt;

use super::{CiDeviceId, ProfileChannels, ProfileId, ProfileTable};

/// What a Responder asks before it enables a Profile for a Set Profile On or an offer.
pub trait ProfileRule: fmt::Debug + Send + Sync {
    /// Whether `profile` may be enabled at `address` for `channels` Channels, while the Profiles
    /// `enabled` are. `enabled` is the device's table as it is: the entry of `profile` at
    /// `address`, if it has one, is the one being replaced and does not count.
    fn admit(
        &self,
        enabled: &ProfileTable,
        address: CiDeviceId,
        profile: ProfileId,
        channels: ProfileChannels,
    ) -> bool;
}

/// The rule that admits every Profile: what a Responder applies until it is given another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AdmitAll;

impl ProfileRule for AdmitAll {
    fn admit(&self, _: &ProfileTable, _: CiDeviceId, _: ProfileId, _: ProfileChannels) -> bool {
        true
    }
}
