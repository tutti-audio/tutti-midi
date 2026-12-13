//! Ends the notes, pedals and pitch bends that a MIDI sender left on.
//!
//! When a connection drops, the sender cannot send its Note Offs, so a receiver would keep sounding.
//! [`Held`] remembers what a sender has switched on and builds the messages that switch it off.
//! [`must_arrive`] and [`is_panic_controller`] pick out the messages a full queue should drop last.
//! [`NoteKey`] identifies a note by its Group, Channel and note number, and [`Sustain`] reads a
//! change of the sustain pedal.

mod address_index;
mod group_channel_index;
mod held;
mod key;

pub(crate) use address_index::{ADDRESSES, address_index, address_of_lane};
pub use group_channel_index::GroupChannelIndex;
pub use held::{Held, HeldControllers, KeyBitset, KeyBitsetIter, ReleaseError};
pub use key::{NoteKey, Sustain, is_panic_controller, must_arrive};
