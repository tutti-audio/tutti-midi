//! Recovery when a link breaks: what a source holds down, and which messages a queue that must
//! drop one keeps.
//!
//! [`Held`] folds in what a source sent (the notes it started, a pedal or bend off its normal
//! position) and releases what it left held. [`NoteKey`] names a held note by its Group, Channel
//! and Note Number, whichever protocol carried it. [`must_arrive`] and [`is_panic_controller`]
//! are the messages whose loss leaves a sound hanging, and [`Sustain`] reads the sustain pedal.

mod address_index;
mod group_channel_index;
mod held;
mod key;

pub(crate) use address_index::{ADDRESSES, address_index, address_of_lane};
pub use group_channel_index::GroupChannelIndex;
pub use held::{Held, HeldControllers, KeyBitset, KeyBitsetIter, ReleaseError};
pub use key::{NoteKey, Sustain, is_panic_controller, must_arrive};
