//! The translation between MIDI 1.0 and MIDI 2.0: the stateless conversions,
//! `Midi1Translator` and the stateful `Midi2Translator`.

/// A test wraps what must not allocate in `assert_no_alloc`, which aborts on an allocation.
#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

mod alloc;
mod channel_voice;
mod midi1_translator;
mod midi2_translator;
mod properties;
