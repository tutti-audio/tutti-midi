//! A channel as a table position: an address, and a channel of one protocol.

mod address_index;
mod group_channel_index;

pub(crate) use address_index::{ADDRESSES, address_of_lane};
pub use address_index::{address_from_index, address_index};
pub use group_channel_index::GroupChannelIndex;
