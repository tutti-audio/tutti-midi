//! A channel of one protocol, as a table position.

use tutti_units::Unit;

use super::address_index::{ADDRESSES, address_index, address_of_lane};
use tutti_ump::Address;
use tutti_ump::stream::Protocol;

/// A number from 0 to 511 identifying one Channel of one Group in one protocol, for indexing
/// arrays of per-channel state. MIDI 1.0 channels are 0 to 255 and MIDI 2.0 channels 256 to 511.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Unit)]
#[cfg_attr(feature = "serde", unit(Serde))]
#[unit(range(min = 0, max = 511))]
pub struct GroupChannelIndex(u16);

impl GroupChannelIndex {
    /// The number of values: 512 (two protocols, sixteen Groups, sixteen Channels).
    pub const COUNT: usize = 2 * ADDRESSES;

    /// Returns the index of `address` in `protocol`.
    #[must_use]
    pub const fn at(protocol: Protocol, address: Address) -> Self {
        match protocol {
            Protocol::Midi1 => Self(address_index(address) as u16),
            Protocol::Midi2 => Self(ADDRESSES as u16 + address_index(address) as u16),
        }
    }

    /// Returns an iterator over every index in order.
    ///
    /// ```
    /// use tutti_midi_device::recovery::GroupChannelIndex;
    ///
    /// assert_eq!(GroupChannelIndex::all().len(), GroupChannelIndex::COUNT);
    /// assert_eq!(GroupChannelIndex::all().next_back().map(GroupChannelIndex::index), Some(511));
    /// assert_eq!(GroupChannelIndex::all().next().map(GroupChannelIndex::index), Some(0));
    /// ```
    pub fn all() -> impl ExactSizeIterator<Item = GroupChannelIndex> + DoubleEndedIterator + Clone {
        (0..Self::COUNT as u16).map(GroupChannelIndex)
    }

    /// Returns the index as a `usize`, from 0 to [`COUNT`](Self::COUNT) minus 1.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// The protocol: [`Protocol::Midi1`] or [`Protocol::Midi2`].
    #[must_use]
    pub const fn protocol(self) -> Protocol {
        if self.0 as usize >= ADDRESSES {
            Protocol::Midi2
        } else {
            Protocol::Midi1
        }
    }

    /// The Group and Channel.
    #[must_use]
    pub const fn address(self) -> Address {
        address_of_lane((self.0 & 0xff) as u8)
    }
}
