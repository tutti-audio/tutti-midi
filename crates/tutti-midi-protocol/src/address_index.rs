//! An address as a table position.

use core::ops::Range;

use tutti_ump::{Address, MidiChannel, MidiGroup};

/// How many addresses there are: sixteen Groups of sixteen Channels, the length of a table
/// indexed by [`address_index`].
pub(crate) const ADDRESSES: usize = (MidiGroup::MAX.index() + 1) * CHANNELS;

/// The Channels of one Group.
const CHANNELS: usize = MidiChannel::MAX.index() + 1;

/// The Group and Channel of `address` as one table index, `0..256`: the group's index times
/// sixteen, plus the channel's.
///
/// ```
/// use tutti_midi_protocol::address_index;
/// use tutti_ump::{Address, MidiChannel, MidiGroup};
///
/// let address = Address { group: MidiGroup::new(2).unwrap(), channel: MidiChannel::new(5).unwrap() };
/// assert_eq!(address_index(address), 37);
/// ```
#[inline]
#[must_use]
pub const fn address_index(address: Address) -> usize {
    address.group.index() * CHANNELS + address.channel.index()
}

/// The address at table position `index` ([`address_index`]'s inverse), or `None` from 256 up.
///
/// ```
/// use tutti_midi_protocol::address_from_index;
///
/// assert!(address_from_index(255).is_some());
/// assert_eq!(address_from_index(256), None);
/// ```
#[inline]
#[must_use]
pub const fn address_from_index(index: usize) -> Option<Address> {
    if index < ADDRESSES {
        Some(address_of_lane(index as u8))
    } else {
        None
    }
}

/// The address of the table position `lane`: the Group in its high four bits, the Channel in
/// its low four.
#[inline]
pub(crate) const fn address_of_lane(lane: u8) -> Address {
    Address {
        group: MidiGroup::masked(lane >> 4),
        channel: MidiChannel::masked(lane),
    }
}

/// The positions of `group`'s Channels in a table indexed by [`address_index`].
pub(crate) const fn group_range(group: MidiGroup) -> Range<usize> {
    let first = group.index() * CHANNELS;
    first..first + CHANNELS
}
