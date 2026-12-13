//! What a sender writes of a stream of packets: the cut between messages, the SysEx 8 Stream IDs
//! and the random Product Instance Id.

/// A test runs what must not allocate through `rt_alloc::in_block`, which aborts on an allocation.
#[global_allocator]
static ALLOC: rt_alloc::RtAllocCheck = rt_alloc::RtAllocCheck;

mod alloc;
mod name;
#[path = "../common/rt_alloc.rs"]
mod rt_alloc;
mod spans;
mod sysex8_stream_ids;
