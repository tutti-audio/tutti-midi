//! A channel and its state: an address as a table position, a channel of one protocol as a
//! table position, and what a channel voice message does to the state of its channel.

mod address_index;
mod group_channel_index;
mod state;

pub(crate) use address_index::{ADDRESSES, address_of_lane};
pub use address_index::{address_from_index, address_index};
pub use group_channel_index::GroupChannelIndex;
pub use state::{ChannelEffect, ChannelMode, ChannelState, MonoChannels, StateValue};
