//! Recognises a saved device once it is open.
//!
//! The listing ([`DeviceInfo`]) only says what a port is called. After opening it, the device can
//! identify itself with a Device Identity (manufacturer, family, model, revision: M2-104 7.1.3,
//! the MIDI 1.0 Identity Reply, MIDI-CI Discovery) and a Product Instance Id (M2-104 7.1.5; M2-101
//! 5.8.3.1: it should match the Serial Number, be unique per Manufacturer/Family/Model and
//! persistent across power cycles). This module compares those with what you saved.
//!
//! A Device Identity is the same for every unit of a model, so it can show a device is *not* the
//! saved one but never that it is; only an equal Product Instance Id shows the same unit.
//! [`DeviceTable::resolve`](crate::DeviceTable::resolve) works on the listing before anything is
//! opened; the comparison here runs after the device is open.

use tutti_midi1::device_inquiry::IdentityReply;

use super::id::DeviceInfo;
use tutti_ump::stream::ProductInstanceId;

/// What a device has said about itself: its Device Identity and its Product Instance Id.
///
/// Each is `None` until a message carries it. [`or`](Self::or) combines two sources and fills a
/// field only where this value has nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Learned {
    identity: Option<IdentityReply>,
    product_instance_id: Option<ProductInstanceId>,
}

impl Learned {
    /// Creates the record from a Device Identity and a Product Instance Id, each `None` until a
    /// message carries it. `Learned::default()` knows nothing.
    #[must_use]
    pub const fn new(
        identity: Option<IdentityReply>,
        product_instance_id: Option<ProductInstanceId>,
    ) -> Self {
        Self {
            identity,
            product_instance_id,
        }
    }

    /// Returns the Device Identity, if the device said one.
    #[must_use]
    pub const fn identity(&self) -> Option<&IdentityReply> {
        self.identity.as_ref()
    }

    /// Returns the Product Instance Id, if the device said one.
    #[must_use]
    pub const fn product_instance_id(&self) -> Option<&ProductInstanceId> {
        self.product_instance_id.as_ref()
    }

    /// Returns `true` if nothing is known.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.identity.is_none() && self.product_instance_id.is_none()
    }

    /// Returns `self` with each field `other` knows filled in where `self` has none.
    ///
    /// Put the source that describes a whole Endpoint first (`endpoint.or(peer)`): a MIDI-CI peer
    /// speaks for one Function Block only, so it just fills what the Endpoint left out.
    #[must_use]
    pub fn or(self, other: Self) -> Self {
        Self {
            identity: self.identity.or(other.identity),
            product_instance_id: self.product_instance_id.or(other.product_instance_id),
        }
    }

    /// Compares `self`, what was saved, with what the device says `now`.
    ///
    /// - A field known on both sides and different is [`Match::Different`],
    ///   whichever field it is.
    /// - Else, equal Product Instance Ids on both sides is
    ///   [`Match::SameUnit`] (the identities agree, or one side has none).
    /// - Else equal Device Identities on both sides is [`Match::SameModel`]:
    ///   another unit of the model answers alike.
    /// - Else nothing was comparable: `None`.
    #[must_use]
    pub(crate) fn compare(&self, now: &Self) -> Option<Match> {
        let instance = both(self.product_instance_id, now.product_instance_id);
        let identity = both(self.identity, now.identity);
        match (instance, identity) {
            (Some(false), _) | (_, Some(false)) => Some(Match::Different),
            (Some(true), _) => Some(Match::SameUnit),
            (None, Some(true)) => Some(Match::SameModel),
            (None, None) => None,
        }
    }
}

/// Whether two values known on both sides are equal; `None` when either side is unknown.
fn both<T: PartialEq>(a: Option<T>, b: Option<T>) -> Option<bool> {
    Some(a? == b?)
}

/// How a saved device compares with what a device now says of itself (see [`SavedDevice::confirm`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Match {
    /// Both sides have a Product Instance Id and it is the same: this is the saved unit.
    SameUnit,
    /// The Device Identity is the same and no Product Instance Id is known on both sides: this is
    /// the saved model, which may be another unit of it.
    SameModel,
    /// A field known on both sides differs: this is not the saved device.
    Different,
}

/// A device your application remembers: its row in the listing and what it said of itself when
/// it was last open.
///
/// Find it again with [`DeviceTable::resolve`](crate::DeviceTable::resolve) on
/// [`info`](Self::info), then, once the device is open and has spoken, call
/// [`confirm`](Self::confirm). With the `serde` feature the `learned` part may be missing, so a
/// file that kept only a [`DeviceInfo`] reads as a saved device that knows nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SavedDevice {
    info: DeviceInfo,
    #[cfg_attr(feature = "serde", serde(default))]
    learned: Learned,
}

impl SavedDevice {
    /// Creates a saved device from its listing row and what it said of itself.
    #[must_use]
    pub const fn new(info: DeviceInfo, learned: Learned) -> Self {
        Self { info, learned }
    }

    /// Returns the listing row, for [`DeviceTable::resolve`](crate::DeviceTable::resolve).
    #[must_use]
    pub const fn info(&self) -> &DeviceInfo {
        &self.info
    }

    /// Returns what the device said of itself.
    #[must_use]
    pub const fn learned(&self) -> &Learned {
        &self.learned
    }

    /// Compares what the device says `now` with what was saved.
    ///
    /// Returns [`Match::Different`] if any field known on both sides differs, otherwise
    /// [`Match::SameUnit`] if both sides have the same Product Instance Id, otherwise
    /// [`Match::SameModel`] if both sides have the same Device Identity, and `None` if nothing
    /// could be compared.
    #[must_use]
    pub fn confirm(&self, now: &Learned) -> Option<Match> {
        self.learned.compare(now)
    }
}

#[cfg(test)]
mod tests;
