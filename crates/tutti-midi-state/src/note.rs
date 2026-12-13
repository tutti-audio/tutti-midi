//! The notes a source sounds: a note's id and key, and the keys and controllers held.

mod held;
mod id;
mod key;

pub use held::{Held, HeldControllers, KeyBitset, KeyBitsetIter, ReleaseError};
pub use id::NoteId;
pub use key::{NoteKey, NoteKeyEvent, is_panic_controller, must_arrive};
