//! Notes and held controllers: the note ids, the key events, what a source holds and releases, and
//! the guarantee that none of it allocates.

/// A test runs what must not allocate through `rt_alloc::in_block`, which aborts on an allocation.
#[global_allocator]
static ALLOC: rt_alloc::RtAllocCheck = rt_alloc::RtAllocCheck;

mod alloc;
mod held_controllers;
mod note_id;
mod note_key_event;
#[path = "../common/rt_alloc.rs"]
mod rt_alloc;
#[path = "../common/support.rs"]
mod support;
