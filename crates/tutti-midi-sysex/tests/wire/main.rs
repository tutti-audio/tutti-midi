//! Wire values: Universal System Exclusive, the MIDI Tuning Standard, time code and the
//! range contract of this crate's constants.

/// A test wraps what must not allocate in `assert_no_alloc`, which aborts on an allocation.
#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

mod alloc;
mod file_dump;
mod mtc_cueing;
mod mtc_user_bits;
mod notation;
mod persisted;
mod ranges;
mod sample_dump;
mod show_control;
mod tuning;
mod universal;
mod wire_enums;
