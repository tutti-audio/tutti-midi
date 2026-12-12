//! The channels of an MPE zone (M2-120 §2.1, §3.1; the layout both kinds of zone share).
//!
//! A Profile zone is enabled on a Manager Channel with a number of channels
//! (§3.1 steps 3 and 5): the Manager is the lowest and the Members are the
//! channels above it, so the zone ends by channel 16.

use crate::MpeChannels;
use tutti_ump::MidiChannel;

/// The channels of one MPE Profile zone: the Manager Channel, which is the
/// lowest, and the Member Channels above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MpeZoneSpan {
    manager: MidiChannel,
    channels: MpeChannels,
}

impl MpeZoneSpan {
    /// The zone of `channels` channels from `manager` up, or `None` when it
    /// would run past channel 16.
    #[must_use]
    pub const fn new(manager: MidiChannel, channels: MpeChannels) -> Option<Self> {
        if manager.get() + channels.get() <= MidiChannel::MAX.get() + 1 {
            Some(Self { manager, channels })
        } else {
            None
        }
    }

    /// The Manager Channel.
    #[must_use]
    pub const fn manager(self) -> MidiChannel {
        self.manager
    }

    /// How many channels the zone has, the Manager Channel included.
    #[must_use]
    pub const fn channels(self) -> MpeChannels {
        self.channels
    }

    /// The Member Channels, in order.
    pub fn members(self) -> impl Iterator<Item = MidiChannel> + Clone {
        ((self.manager.get() + 1)..self.end()).filter_map(MidiChannel::new)
    }

    /// Whether `channel` is the Manager or a Member.
    #[must_use]
    pub const fn contains(self, channel: MidiChannel) -> bool {
        channel.get() >= self.manager.get() && channel.get() < self.end()
    }

    /// Whether the two zones share a channel.
    #[must_use]
    pub const fn overlaps(self, other: Self) -> bool {
        self.manager.get() < other.end() && other.manager.get() < self.end()
    }

    /// The channel number above the zone's last, `16` for one that ends on
    /// channel 16.
    const fn end(self) -> u8 {
        self.manager.get() + self.channels.get()
    }
}
