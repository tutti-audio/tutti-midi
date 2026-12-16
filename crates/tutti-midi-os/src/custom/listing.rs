//! [`Listing`]: a snapshot of the ports a backend's system offers.

use std::collections::BTreeSet;

use crate::{Port, PortId};

/// A snapshot of the ports the backend's system offers, as [`Context::list`](crate::custom::Context::list)
/// takes it.
///
/// The client compares it with the previous snapshot. A port that is new, or whose name, direction,
/// protocol or endpoint changed, is reported as [`Event::Present`](crate::Event::Present). A port
/// that is no longer listed is reported as [`Event::Gone`](crate::Event::Gone), and any
/// [`Input`](crate::Input) or [`Output`](crate::Output) open on it ends with
/// [`Error::NotFound`](crate::Error::NotFound).
///
/// `Listing` is `Send` and `Sync`.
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Listing {
    pub(crate) ports: Vec<Port>,
    pub(crate) replaced: BTreeSet<PortId>,
}

impl Listing {
    /// A listing of `ports`, with no port replaced.
    #[must_use]
    pub fn new(ports: Vec<Port>) -> Self {
        Self {
            ports,
            replaced: BTreeSet::new(),
        }
    }

    /// This listing, with `ids` marked as ports that now name a different device even though the
    /// snapshot shows an identical port (ALSA reuses client numbers). Each is reported `Gone` and
    /// then `Present`, so an id never names another device without a report.
    #[must_use]
    pub fn with_replaced(mut self, ids: impl IntoIterator<Item = PortId>) -> Self {
        self.replaced.extend(ids);
        self
    }

    /// Every port present. A port that is not here is gone.
    #[must_use]
    pub fn ports(&self) -> &[Port] {
        &self.ports
    }

    /// The ids of the ports that now name a different device.
    pub fn replaced(&self) -> impl Iterator<Item = PortId> + '_ {
        self.replaced.iter().copied()
    }
}
