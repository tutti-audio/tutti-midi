use tutti_ump::{Form, Ump};

use super::*;

/// `MIDIEventPacket`'s timestamp (two words) and word count (one).
const PACKET_HEADER_WORDS: usize = 3;

/// A Note On of MIDI 2.0: two words.
fn note(key: u32) -> Ump {
    Ump::masked([0x4090_0000 | (key << 8), 0x8000_0000, 0, 0])
}

/// A Note On of MIDI 1.0 in UMP: one word.
fn midi1_note(key: u32) -> Ump {
    Ump::masked([0x2090_0000 | (key << 8) | 0x40, 0, 0, 0])
}

/// A System Exclusive 7 packet of `form` carrying `data` (four words).
fn sysex(form: Form, data: &[u8]) -> Ump {
    let mut words = [
        0x3000_0000 | ((form as u32) << 20) | data.len() as u32,
        0,
        0,
        0,
    ];
    for (at, byte) in data.iter().enumerate() {
        words[1 + at / 4] |= u32::from(*byte) << (24 - 8 * (at % 4));
    }
    Ump::masked([words[0], words[1], 0, 0])
}

/// What one packet takes: its words and the header of its place in the list.
#[test]
fn a_packet_takes_its_words_and_a_header() {
    assert_eq!(list_words(&midi1_note(60)), 1 + PACKET_HEADER_WORDS);
    assert_eq!(list_words(&note(60)), 2 + PACKET_HEADER_WORDS);
}

/// A batch of one-word packets goes in lists of exactly as many as fit, and the lists together are
/// the whole batch.
#[test]
fn a_batch_is_cut_into_lists_that_each_fit_and_that_add_up() {
    let batch: Vec<Ump> = (0..10_000).map(|n| midi1_note(n % 128)).collect();
    let per_list = MAX_LIST_WORDS / (1 + PACKET_HEADER_WORDS);
    let mut taken = 0;
    let mut lists = Vec::new();
    while taken < batch.len() {
        let call = list_prefix_len(&batch[taken..]);
        assert!(call > 0);
        assert!(
            batch[taken..taken + call]
                .iter()
                .map(list_words)
                .sum::<usize>()
                <= MAX_LIST_WORDS
        );
        lists.push(call);
        taken += call;
    }
    assert_eq!(taken, batch.len());
    assert_eq!(lists, [per_list, per_list, batch.len() - 2 * per_list]);
}

/// A call of two-word packets takes as many as fit: the next one would pass the limit.
#[test]
fn the_prefix_is_the_most_that_fit() {
    let batch: Vec<Ump> = (0..5_000).map(|n| note(n % 128)).collect();
    let call = list_prefix_len(&batch);
    assert_eq!(call, MAX_LIST_WORDS / (2 + PACKET_HEADER_WORDS));
    assert!(batch[..call].iter().map(list_words).sum::<usize>() <= MAX_LIST_WORDS);
    assert!(batch[..=call].iter().map(list_words).sum::<usize>() > MAX_LIST_WORDS);
}

/// A message of several packets is never cut: at the end of a list it moves to the next whole.
#[test]
fn a_message_of_several_packets_is_not_cut() {
    let per_packet = 1 + PACKET_HEADER_WORDS;
    let mut batch: Vec<Ump> = (0..MAX_LIST_WORDS / per_packet - 1)
        .map(|_| midi1_note(60))
        .collect();
    let singles = batch.len();
    // Two packets of one message do not fit in the room that is left, which is one packet's worth
    // plus the header.
    batch.push(sysex(Form::Start, &[1, 2, 3, 4, 5, 6]));
    batch.push(sysex(Form::End, &[7]));
    let call = list_prefix_len(&batch);
    assert_eq!(
        call, singles,
        "the message that does not fit waits for the next list"
    );
    assert!(list_prefix_len(&batch[call..]) == 2, "and goes in whole");
}

/// A message longer than one list is named by its first packet, and a call of messages that each
/// fit has none.
#[test]
fn a_message_longer_than_one_list_is_named() {
    assert_eq!(first_too_long(&[]), None);
    assert_eq!(first_too_long(&[midi1_note(60), note(61)]), None);
    let mut batch = vec![midi1_note(60), sysex(Form::Start, &[1, 2, 3, 4, 5, 6])];
    batch.extend((0..MAX_LIST_WORDS / 2).map(|_| sysex(Form::Continue, &[1, 2, 3, 4, 5, 6])));
    batch.push(sysex(Form::End, &[7]));
    assert_eq!(first_too_long(&batch), Some(1));
    // Taken apart at the long message, the packets before it are whole messages that fit.
    assert_eq!(first_too_long(&batch[..1]), None);
}

/// A call fits one list when its words and headers are within the limit, and not one word over.
#[test]
fn a_call_fits_one_list_up_to_the_limit() {
    let at_most: Vec<Ump> = (0..MAX_LIST_WORDS / (1 + PACKET_HEADER_WORDS))
        .map(|_| midi1_note(1))
        .collect();
    assert!(fits(&at_most));
    let mut over = at_most;
    over.push(midi1_note(1));
    assert!(!fits(&over));
    assert!(fits(&[]));
}
