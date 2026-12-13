//! What a sender writes of a stream of packets: the cut between messages.

/// A test runs what must not allocate through `rt_alloc::in_block`, which aborts on an allocation.
#[global_allocator]
static ALLOC: rt_alloc::RtAllocCheck = rt_alloc::RtAllocCheck;

mod alloc;
#[path = "../common/rt_alloc.rs"]
mod rt_alloc;
