//! Wire values: Universal System Exclusive, the MIDI Tuning Standard, time
//! values, Flex data and the range contract of this crate's fields.

/// A test wraps what must not allocate in `assert_no_alloc`, which aborts on an allocation.
#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

mod address_index;
mod alloc;
mod channel_state;
mod file_dump;
mod flex;
mod held_controllers;
mod mono_mode;
mod mpe_zone_span;
mod mtc_cueing;
mod mtc_user_bits;
mod name;
mod notation;
mod note_id;
mod note_key_event;
mod persisted;
mod ranges;
mod sample_dump;
mod show_control;
mod spans;
mod sysex8_stream_ids;
mod time;
mod tuning;
mod universal;
mod wire_enums;
