use tutti_ump::{Form, Group, Message, sysex7};

use super::*;

fn note(n: u32) -> Ump {
    Ump::masked([0x2090_3C00 | n, 0, 0, 0])
}

fn sysex(form: Form, data: &[u8]) -> Ump {
    Ump::from(Message::SysEx7(
        Group::MIN,
        sysex7::Packet::new(form, data).unwrap(),
    ))
}

fn packets(ump: &Ump) -> usize {
    let _ = ump;
    1
}

fn words(ump: &Ump) -> usize {
    ump.words().len()
}

/// A prefix of whole messages that fits is taken, and the first that does not fit ends it.
#[test]
fn the_prefix_ends_at_the_first_message_that_does_not_fit() {
    let batch = [note(1), note(2), note(3), note(4)];
    assert_eq!(whole_messages(&batch, 0, packets), 0);
    assert_eq!(whole_messages(&batch, 3, packets), 3);
    assert_eq!(whole_messages(&batch, 99, packets), 4);
    assert_eq!(whole_messages(&[], 5, packets), 0);
}

/// A message of several packets is taken whole or not at all, never cut at its packets.
#[test]
fn a_message_of_several_packets_is_taken_whole_or_not_at_all() {
    let batch = [
        note(1),
        sysex(Form::Start, &[1, 2, 3, 4, 5, 6]),
        sysex(Form::End, &[7]),
        note(2),
    ];
    assert_eq!(
        whole_messages(&batch, 1, packets),
        1,
        "the SysEx does not fit"
    );
    assert_eq!(whole_messages(&batch, 2, packets), 1, "half of it does not");
    assert_eq!(whole_messages(&batch, 3, packets), 3);
    assert_eq!(whole_messages(&batch, 4, packets), 4);
}

/// The weight is the packet's words where a transmission is counted in words: a note is one word
/// (type 2 is 32 bits) and a SysEx7 packet is two.
#[test]
fn a_transmission_counts_words() {
    let batch = [note(1), sysex(Form::Complete, &[1]), note(2)];
    assert_eq!(words(&batch[0]), 1);
    assert_eq!(words(&batch[1]), 2);
    assert_eq!(whole_messages(&batch, 2, words), 1);
    assert_eq!(whole_messages(&batch, 3, words), 2);
    assert_eq!(whole_messages(&batch, 4, words), 3);
}
