//! What a push of the byte-stream writer leaves unsent.

use tutti_ump::byte_stream::Pushed;
use tutti_ump::tutti_units::Losses;

/// The packets taken for sending that will never be sent, after `pushed`: those the writer gave
/// up (a System Exclusive message past its capacity, or broken off), and, when the port refused
/// what the writer made, those it was made from.
pub(crate) fn not_sent(pushed: &Pushed<'_>, refused: bool) -> Losses {
    let made_of = if refused { pushed.packets } else { 0 };
    Losses::lost((pushed.abandoned_packets + made_of) as u64)
}
