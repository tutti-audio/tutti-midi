//! [`Listing`]: a snapshot of the ports a backend's system offers.

use std::collections::BTreeSet;

use crate::{Port, PortId};

/// The ports a backend's system has right now, to give to
/// [`Context::list`](crate::custom::Context::list).
///
/// The client compares it with the one before. A new port, or one whose name, direction, protocol
/// or endpoint changed, is reported as [`Event::Present`](crate::Event::Present). A port that is
/// missing is reported as [`Event::Gone`](crate::Event::Gone), and inputs and outputs open on it
/// end with [`Error::NotFound`](crate::Error::NotFound).
///
/// # Examples
///
/// ```
/// use tutti_midi_os::custom::Listing;
/// use tutti_midi_os::PortId;
///
/// let listing = Listing::new(Vec::new()).with_replaced([PortId::from(3)]);
/// assert!(listing.ports().is_empty());
/// assert_eq!(listing.replaced().collect::<Vec<_>>(), [PortId::from(3)]);
/// ```
///
/// `Listing` is `Send` and `Sync`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Listing {
    pub(crate) ports: Vec<Port>,
    pub(crate) replaced: BTreeSet<PortId>,
}

impl Listing {
    /// Creates a listing of `ports`, with none marked as replaced.
    ///
    /// # Examples
    ///
    /// See the [type's example](Self#examples).
    #[must_use]
    pub fn new(ports: Vec<Port>) -> Self {
        Self {
            ports,
            replaced: BTreeSet::new(),
        }
    }

    /// Marks ids that now belong to a different device, although the port looks the same.
    ///
    /// ALSA reuses client numbers, for one. Each is reported `Gone` and then `Present`, so an id
    /// never changes device without a report.
    ///
    /// # Examples
    ///
    /// See the [type's example](Self#examples).
    #[must_use]
    pub fn with_replaced(mut self, ids: impl IntoIterator<Item = PortId>) -> Self {
        self.replaced.extend(ids);
        self
    }

    /// Returns every port present. A port that is not here is gone.
    #[must_use]
    pub fn ports(&self) -> &[Port] {
        &self.ports
    }

    /// Returns the ids marked as now belonging to a different device.
    pub fn replaced(&self) -> impl Iterator<Item = PortId> + '_ {
        self.replaced.iter().copied()
    }
}
