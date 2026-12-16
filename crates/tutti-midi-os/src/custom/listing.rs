//! [`Listing`]: the whole list of ports one look at the system found.

use std::collections::BTreeSet;

use crate::{Port, PortId};

/// The whole list of ports one look at the system found, and the ports whose owner changed.
///
/// [`Context::list`](crate::custom::Context::list) takes it. The client compares it with the list it keeps: a port that is new,
/// or changed in its name, direction, protocol or endpoint, is reported
/// [`Present`](crate::Event::Present); one that is no longer in the list, is reported
/// [`Gone`](crate::Event::Gone), and ends the handles open on it with [`Error::NotFound`](crate::Error::NotFound).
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

    /// This listing with `ids` named as the ports whose owner changed though the listing shows
    /// an identical one (ALSA reuses a client number): each is reported `Gone` and then
    /// `Present`, so an id never silently names another device.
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

    /// The ids of the ports that have a new owner.
    pub fn replaced(&self) -> impl Iterator<Item = PortId> + '_ {
        self.replaced.iter().copied()
    }
}
