//! A saved Property Exchange state reads back as the state it was, and the document's shape
//! is the one apps persist: renaming a variant or a field breaks saved files, so the text is
//! pinned. Run with `--features serde`.
#![cfg(feature = "serde")]

/// A test wraps what must not allocate in `assert_no_alloc`, which aborts on an allocation.
#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

mod media_type;
mod saved_state;
