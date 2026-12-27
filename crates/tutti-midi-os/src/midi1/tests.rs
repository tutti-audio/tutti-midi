use tutti_ump::Ump;

use super::*;
use tutti_ump::byte_stream::Writer;
use tutti_ump::tutti_units::Losses;

/// M2-104 section 7.3: `0x90 0x3C 0x64` is the word `0x2090_3C64`; a Program Change has one data
/// byte and the rest of the word is zero (`0x20C3_0A00`); System Real Time (7.6) is the status
/// alone (`0x10F8_0000`).
#[test]
fn bytes_become_the_packets_of_the_spec() {
    let mut reader = Reader::new();
    let mut out = Vec::new();
    reader.push(&[0x90, 0x3C, 0x64, 0xC3, 0x0A, 0xF8], |ump| {
        out.push(ump.words()[0])
    });
    assert_eq!(out, [0x2090_3C64, 0x20C3_0A00, 0x10F8_0000]);
}

/// A message split over two calls (two driver buffers) is one message; running status carries
/// across them.
#[test]
fn running_status_and_a_split_note_on_complete() {
    let mut reader = Reader::new();
    let mut words = Vec::new();
    reader.push(&[0x90, 0x3C], |ump| words.push(ump.words()[0]));
    assert!(words.is_empty());
    reader.push(&[0x64, 0x3E, 0x40], |ump| words.push(ump.words()[0]));
    assert_eq!(words, [0x2090_3C64, 0x2090_3E40]);
}

/// A System Exclusive message split over two driver buffers is one SysEx7 packet when it fits
/// one: `F0 7E 7F | 06 01 F7` is `0x3004_7E7F, 0x0601_0000` (M2-104 section 7.7).
#[test]
fn a_sysex_split_over_two_buffers_is_one_complete_packet() {
    let mut reader = Reader::new();
    let mut packets = Vec::new();
    reader.push(&[0xF0, 0x7E, 0x7F], |ump| packets.push(ump));
    assert!(packets.is_empty(), "nothing until the message ends");
    reader.push(&[0x06, 0x01, 0xF7], |ump| packets.push(ump));
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].words(), [0x3004_7E7F, 0x0601_0000]);
}

/// A longer message is a Start, Continue packets and an End, as the spec's packet forms say.
#[test]
fn a_long_sysex_is_a_start_and_an_end() {
    let mut reader = Reader::new();
    let mut packets = Vec::new();
    reader.push(&[0xF0, 1, 2, 3, 4, 5, 6, 7, 8, 0xF7], |ump| {
        packets.push(ump)
    });
    assert_eq!(
        packets
            .iter()
            .map(|p| p.words()[0] >> 16)
            .collect::<Vec<_>>(),
        [0x3016, 0x3032]
    );
}

/// A transport that delivers one message at a time (a Web MIDI event) ends it there: running
/// status does not carry into the next, which is read with its own status.
#[test]
fn the_end_of_a_message_forgets_running_status() {
    let mut reader = Reader::new();
    let mut words = Vec::new();
    reader.push(&[0x90, 0x3C, 0x64], |ump| words.push(ump.words()[0]));
    reader.end_of_message();
    reader.push(&[0x3E, 0x40], |ump| words.push(ump.words()[0]));
    assert_eq!(
        words,
        [0x2090_3C64],
        "two data bytes with no status are no message"
    );
    reader.push(&[0x90, 0x3E, 0x40], |ump| words.push(ump.words()[0]));
    assert_eq!(words, [0x2090_3C64, 0x2090_3E40]);
}

/// A reset forgets a System Exclusive message in progress: the bytes that follow are read afresh,
/// not as the rest of it.
#[test]
fn a_reset_forgets_a_sysex_message_in_progress() {
    let mut reader = Reader::new();
    let mut packets = Vec::new();
    reader.push(&[0xF0, 0x7E, 0x7F], |ump| packets.push(ump));
    reader.reset();
    reader.push(&[0x06, 0x01, 0xF7], |ump| packets.push(ump));
    assert!(
        packets.is_empty(),
        "the end of a message that was forgotten completes nothing"
    );
    reader.push(&[0x90, 0x3C, 0x64], |ump| packets.push(ump));
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].words()[0], 0x2090_3C64);
}

/// A Registered Parameter Number is four Control Changes on the wire, 101, 100, 6 and 38 (the
/// parameter's MSB and LSB, then the value's), and a byte stream is no more than that: each is
/// its own MIDI 1.0 Channel Voice packet, in order, with running status carried between them.
#[test]
fn an_rpn_is_four_control_changes() {
    let mut reader = Reader::new();
    let mut words = Vec::new();
    reader.push(&[0xB0, 101, 0, 100, 0, 6, 12, 38, 0], |ump| {
        words.push(ump.words()[0])
    });
    assert_eq!(words, [0x20B0_6500, 0x20B0_6400, 0x20B0_060C, 0x20B0_2600]);
}

/// A SysEx7 packet of form `status` (1 start, 3 end) holding `count` data bytes.
fn sysex7(status: u32, count: u32) -> Ump {
    Ump::masked([
        0x3000_0000 | status << 20 | count << 16 | 0x0102,
        0x0304_0506,
        0,
        0,
    ])
}

/// What is not sent is counted in packets: every packet of a message the writer gives up, and
/// every packet of a message the port refuses (M2-104 section 7.7: a System Exclusive message
/// of several packets).
#[test]
fn what_is_not_sent_is_counted_in_packets() {
    // Room for eight data bytes: the second packet does not fit, and both are given up.
    let mut writer = Writer::new(8);
    assert_eq!(not_sent(&writer.push(sysex7(1, 6)), false), Losses::ZERO);
    assert_eq!(not_sent(&writer.push(sysex7(3, 6)), false), Losses::lost(2));

    // A message of two packets the port takes, and the same one it refuses.
    let mut writer = Writer::new(16);
    assert_eq!(not_sent(&writer.push(sysex7(1, 6)), false), Losses::ZERO);
    assert_eq!(not_sent(&writer.push(sysex7(3, 6)), false), Losses::ZERO);
    assert_eq!(not_sent(&writer.push(sysex7(1, 6)), false), Losses::ZERO);
    assert_eq!(not_sent(&writer.push(sysex7(3, 6)), true), Losses::lost(2));
}
