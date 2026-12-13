//! The notes a source sounds: a note's id and key, the keys and controllers held, and the
//! Per-Note Management policy.

mod held;
mod id;
mod key;
mod per_note_management;

pub use held::{Held, HeldControllers, KeyBitset, KeyBitsetIter, ReleaseError};
pub use id::NoteId;
pub use key::{NoteKey, NoteKeyEvent, NoteKeyEventError, is_panic_controller, must_arrive};
pub use per_note_management::{PerNoteManager, PerNotePolicy};
