use tutti_ump::{Form, Ump};

use super::*;
use crate::midi1::{Reader, Writer};

/// The bytes a single UMP is, through the writer a backend makes.
fn bytes_of(ump: Ump) -> Option<Vec<u8>> {
    let mut writer = Writer::new(64).expect("a writer");
    let mut out = Vec::new();
    append(writer.push(ump), &mut out).then_some(out)
}

/// A MIDI 1.0 Note On in UMP is its three bytes, status first, and a two-byte message its two.
#[test]
fn a_channel_message_is_its_status_and_data_bytes() {
    assert_eq!(
        bytes_of(Ump::masked([0x2093_3C64, 0, 0, 0])),
        Some(vec![0x93, 60, 100])
    );
    assert_eq!(
        bytes_of(Ump::masked([0x20C2_0500, 0, 0, 0])),
        Some(vec![0xC2, 5])
    );
}

/// A System message is its bytes: one for a real time message, two for a Song Select.
#[test]
fn a_system_message_is_its_bytes() {
    assert_eq!(
        bytes_of(Ump::masked([0x10F8_0000, 0, 0, 0])),
        Some(vec![0xF8])
    );
    assert_eq!(
        bytes_of(Ump::masked([0x10F3_0700, 0, 0, 0])),
        Some(vec![0xF3, 7])
    );
}

/// A System Exclusive message of several packets is kept back until it is whole, then is `F0`, its
/// payload and `F7`.
#[test]
fn a_sysex_message_is_framed_when_whole() {
    // Message Type 3, Group 1: the form, the count of data bytes, then up to six data bytes.
    fn packet(form: Form, data: &[u8]) -> Ump {
        let mut words = [
            0x3000_0000 | ((form as u32) << 20) | ((data.len() as u32) << 16),
            0,
            0,
            0,
        ];
        for (at, byte) in data.iter().enumerate() {
            if at < 2 {
                words[0] |= u32::from(*byte) << (8 - 8 * at);
            } else {
                words[1] |= u32::from(*byte) << (24 - 8 * (at - 2));
            }
        }
        Ump::masked(words)
    }
    let mut writer = Writer::new(64).expect("a writer");
    let mut out = Vec::new();
    assert!(!append(
        writer.push(packet(Form::Start, &[1, 2, 3, 4, 5, 6])),
        &mut out
    ));
    assert!(out.is_empty());
    assert!(append(writer.push(packet(Form::End, &[7])), &mut out));
    assert_eq!(out, [0xF0, 1, 2, 3, 4, 5, 6, 7, 0xF7]);
}

/// What the browser sends back is read as it was written: a message in bytes is UMP and returns to the
/// same bytes.
#[test]
fn bytes_in_umps_and_back_are_the_same_bytes() {
    let mut reader = Reader::new();
    for message in [
        vec![0x90, 60, 100],
        vec![0xB1, 7, 90],
        vec![0xFA],
        vec![0xE0, 0, 64],
    ] {
        let mut umps = Vec::new();
        reader.push(&message, |ump| umps.push(ump));
        reader.end_of_message();
        assert_eq!(umps.len(), 1);
        assert_eq!(bytes_of(umps[0]), Some(message));
    }
}
