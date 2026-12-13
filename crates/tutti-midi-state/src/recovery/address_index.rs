//! An address as a table position.

use tutti_ump::{Address, MidiGroup};

use tutti_midi1::MidiChannel;

/// How many addresses there are: sixteen Groups of sixteen Channels, the length of a table
/// indexed by [`address_index`].
pub(crate) const ADDRESSES: usize = (MidiGroup::MAX.index() + 1) * CHANNELS;

/// The Channels of one Group.
const CHANNELS: usize = MidiChannel::MAX.index() + 1;

/// The Group and Channel of `address` as one table index, `0..256`: the group's index times
/// sixteen, plus the channel's.
#[inline]
#[must_use]
pub(crate) const fn address_index(address: Address) -> usize {
    address.group.index() * CHANNELS + address.channel.index()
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

#[cfg(test)]
mod tests;
