//! How much of a batch goes into one `MIDIEventList`: a pure count, the same on every target.

use tutti_ump::Ump;

use crate::batch::whole_messages;

/// The words of an event list a call fills at most. An event list is at most 65 536 bytes, which is
/// 16 384 words, and its own header and each packet's header take some of them; this leaves headroom
/// for them and for alignment.
pub(super) const MAX_LIST_WORDS: usize = 16_000;

const _: () = assert!(
    MAX_LIST_WORDS * 4 < 65_536,
    "an event list is at most 65 536 bytes"
);

/// The words a packet takes in an event list besides its own: `MIDIEventPacket`'s timestamp (two
/// words) and word count (one).
pub(super) const PACKET_HEADER_WORDS: usize = 3;

/// The words a packet takes in an event list.
pub(super) fn list_words(ump: &Ump) -> usize {
    ump.words().len() + PACKET_HEADER_WORDS
}

/// How many packets of `packets`, from the first, go into one event list: whole messages, at most
/// [`MAX_LIST_WORDS`]. Zero only if the first message alone does not fit.
pub(super) fn prefix(packets: &[Ump]) -> usize {
    whole_messages(packets, MAX_LIST_WORDS, list_words)
}

/// The position of the first message of `packets` that alone does not fit one event list, which no
/// call can send.
pub(super) fn first_too_long(packets: &[Ump]) -> Option<usize> {
    let mut at = 0;
    while at < packets.len() {
        match prefix(&packets[at..]) {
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
