//! The bounded queue between a thread that delivers and the reader that calls `next_event`.
//!
//! It is a `crossbeam_queue::ArrayQueue`, which takes its room when it is made and whose `push`
//! and `pop` never allocate and never wait: a push to a full queue gives the item back. The thread
//! that delivers is this crate's input thread, not an audio thread. What the queue refuses is
//! counted in a [`Tally`] beside it, by [`push_or_lose`].
//!
//! `tests/queue` includes this file by its path, to test the code the crate ships: it keeps no
//! `crate::` import.

use crossbeam_queue::ArrayQueue;
use tutti_rt_gauge::Tally;
use tutti_ump::tutti_units::Losses;

/// Appends `item` to `queue`, or counts it lost in `lost` if the queue is full. Returns whether it
/// was kept.
pub(crate) fn push_or_lose<T>(queue: &ArrayQueue<T>, lost: &Tally<Losses>, item: T) -> bool {
    if queue.push(item).is_err() {
        lost.add(Losses::lost(1));
        return false;
    }
    true
}
