//! Addresses the unit tests share.

use tutti_ump::{Address, MidiGroup};

use tutti_midi1::MidiChannel;

/// The address of `channel` on `group`.
pub(crate) const fn at(group: u8, channel: u8) -> Address {
    Address {
        group: MidiGroup::new(group).unwrap(),
        channel: MidiChannel::new(channel).unwrap(),
    }
}
