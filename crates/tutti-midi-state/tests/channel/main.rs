//! Channels: an address's table position, the state a channel voice message sets, and the range
//! contract of the table index.

/// A test runs what must not allocate through `rt_alloc::in_block`, which aborts on an allocation.
#[global_allocator]
static ALLOC: rt_alloc::RtAllocCheck = rt_alloc::RtAllocCheck;

mod address_index;
mod alloc;
mod channel_state;
mod ranges;
#[path = "../common/rt_alloc.rs"]
mod rt_alloc;
