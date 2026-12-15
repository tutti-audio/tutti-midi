use tutti_ump::midi1::channel_voice::{self, NoteNumber};
use tutti_ump::midi1::system::{self, RealTime};
use tutti_ump::midi1::{MidiChannel, U7};

use super::*;

fn ump(first: u32, second: u32) -> Ump {
    Ump::masked([first, second, 0, 0])
}

fn u7(n: u8) -> U7 {
    U7::new(n).unwrap()
}

/// What a message of the three MIDI 1.0 types is, and what has no form (M2-104 Appendix D.2):
/// MIDI 2.0 Channel Voice (type 4), Data (type 5, SysEx8 among them), Flex Data (type D) and UMP
/// Stream (type F); a Utility message other than the NOOP.
#[test]
fn a_packet_has_a_midi1_form_by_its_message_type() {
    for first in [0x2090_3C64, 0x10F8_0000, 0x3004_7E7F, 0x0000_0000] {
        assert!(has_midi1_form(ump(first, 0)), "{first:#010x}");
    }
    for first in [
        0x4090_3C00,
        0x5001_0000,
        0xD010_0000,
        0xF000_0000,
        0x0010_0000, // JR Clock
        0x0020_0000, // JR Timestamp
    ] {
        assert!(!has_midi1_form(ump(first, 0)), "{first:#010x}");
    }
}

/// The position named is the first of the packets that has none.
#[test]
fn the_first_packet_without_a_form_is_named() {
    let note_on = ump(0x2090_3C64, 0);
    let midi2 = ump(0x4090_3C00, 0x8000_0000);
    assert_eq!(first_without_midi1_form(&[]), None);
    assert_eq!(first_without_midi1_form(&[note_on, note_on]), None);
    assert_eq!(first_without_midi1_form(&[note_on, midi2, midi2]), Some(1));
}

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

/// The two ways back: a channel message and a system message from their UMP, on the first Group.
#[test]
fn a_message_makes_its_packet() {
    let channel = MidiChannel::new(3).unwrap();
    let note_on = channel_voice::Message::note_on(NoteNumber::new(60).unwrap(), u7(100));
    assert_eq!(
        channel_voice_ump(MidiChannel::MIN, note_on).words()[0],
        0x2090_3C64
    );
    assert_eq!(
        channel_voice_ump(channel, channel_voice::Message::ProgramChange(u7(10))).words()[0],
        0x20C3_0A00
    );
    assert_eq!(
        system_ump(system::Message::RealTime(RealTime::TimingClock)).words()[0],
        0x10F8_0000
    );
}

/// A Channel Voice or System packet is what the wire carries, and a SysEx7 packet joins.
#[test]
fn packets_become_wire_messages_and_sysex_joins() {
    let mut writer = Writer::new(16).unwrap();
    let note_on = channel_voice::Message::note_on(NoteNumber::new(60).unwrap(), u7(100));
    assert!(matches!(
        writer.push(ump(0x2090_3C64, 0)),
        Wire::Voice(channel, message) if channel == MidiChannel::MIN && message == note_on
    ));
    let clock = system::Message::RealTime(RealTime::TimingClock);
    assert!(matches!(writer.push(ump(0x10F8_0000, 0)), Wire::System(message) if message == clock));
    assert!(matches!(writer.push(ump(0, 0)), Wire::Nothing), "NOOP");
    // F0 1 2 3 4 5 6 7 8 F7 as a Start and an End.
    assert!(matches!(
        writer.push(ump(0x3016_0102, 0x0304_0506)),
        Wire::Nothing
    ));
    let Wire::SysEx(payload) = writer.push(ump(0x3032_0708, 0)) else {
        panic!("the End completes the message");
    };
    assert_eq!(payload.bytes(), [1, 2, 3, 4, 5, 6, 7, 8]);
}

/// A message longer than `sysex_capacity` is dropped whole and counted, never cut.
#[test]
fn a_sysex_past_the_capacity_is_dropped_and_counted() {
    let mut writer = Writer::new(4).unwrap();
    assert!(matches!(
        writer.push(ump(0x3016_0102, 0x0304_0506)),
        Wire::Nothing
    ));
    assert!(matches!(writer.push(ump(0x3032_0708, 0)), Wire::Nothing));
    assert_eq!(writer.dropped().lost, 1);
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
