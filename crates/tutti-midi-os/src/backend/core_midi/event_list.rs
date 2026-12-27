//! How much of a batch goes into one `MIDIEventList`, by the binding's count of its words.

use tutti_core_midi::{EVENT_LIST_MAX_WORDS, event_list_words};
use tutti_ump::Ump;
use tutti_ump::assembler::prefix_len;

/// The words of an event list a call fills at most: the most one holds, less what an empty one
/// takes.
pub(super) const MAX_LIST_WORDS: usize = EVENT_LIST_MAX_WORDS - event_list_words(0, 0);

/// The words a packet takes in an event list, its header there included.
pub(super) const fn list_words(ump: &Ump) -> usize {
    event_list_words(1, ump.words().len()) - event_list_words(0, 0)
}

/// How many packets of `packets`, from the first, go into one event list: whole messages, at most
/// [`MAX_LIST_WORDS`]. Zero only if the first message alone does not fit.
pub(super) fn list_prefix_len(packets: &[Ump]) -> usize {
    prefix_len(packets, |ump| *ump, MAX_LIST_WORDS, list_words)
}

/// The position of the first message of `packets` that alone does not fit one event list, which no
/// call can send.
pub(super) fn first_too_long(packets: &[Ump]) -> Option<usize> {
    let mut at = 0;
    while at < packets.len() {
        match list_prefix_len(&packets[at..]) {
            0 => return Some(at),
            call => at += call,
        }
    }
    None
}

/// Whether all of `packets` go into one event list.
pub(super) fn fits(packets: &[Ump]) -> bool {
    packets.iter().map(list_words).sum::<usize>() <= MAX_LIST_WORDS
}

#[cfg(test)]
mod tests;
