//! Notes and held controllers: the note ids, the key events, what a source holds and releases, and
//! the guarantee that none of it allocates.

/// A test wraps what must not allocate in `assert_no_alloc`, which aborts on an allocation.
#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

mod alloc;
mod held_controllers;
mod note_id;
mod note_key_event;
#[path = "../common/support.rs"]
mod support;
