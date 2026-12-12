//! File Dump (MIDI 1.0 Detailed Specification 4.2.1, "FILE DUMP"): the header, the 7-bit-ized
//! data packet and the request `F0 7E <device ID> 07 <sub-ID#2> ...`, and the handshake a
//! transfer uses.

use tutti_midi_protocol::file_dump::{
    FILE_NAME_MAX_BYTES, FILE_PACKET_MAX_BYTES, FileDataPacket, FileDataPacketError, FileDump,
    FileHeader, FileName, FileNameError, FileRequest, FileType,
};
use tutti_midi_protocol::sample_dump::{Handshake, HandshakeKind, SampleDump};
use tutti_midi_protocol::{
    Addressed, BadChecksum, Checksum, Recipient, SysexDeviceId, Universal, UniversalRead, read,
};
use tutti_ump::sysex::Sysex7Message;
use tutti_ump::{U7, U28};

fn parse(bytes: &[u8]) -> UniversalRead {
    read(Sysex7Message::try_from(bytes).expect("a framed message"))
}

fn framed(destination: Recipient, message: Universal) -> Vec<u8> {
    let payload = Addressed {
        destination,
        message,
    }
    .payload();
    let mut bytes = vec![0xF0];
    bytes.extend(payload.iter().map(|b| b.get()));
    bytes.push(0xF7);
    bytes
}

/// Reads `bytes` as the one message `expected`, to `destination`, and writes it back to `bytes`.
fn round_trips(bytes: &[u8], destination: Recipient, expected: FileDump) {
    assert_eq!(
        parse(bytes),
        UniversalRead::Universal(Addressed {
            destination,
            message: Universal::FileDump(expected),
        }),
        "{bytes:02X?}"
    );
    assert_eq!(
        framed(destination, Universal::FileDump(expected)),
        bytes,
        "{expected:?}"
    );
}

fn u7(raw: u8) -> U7 {
    U7::new(raw).unwrap()
}

fn id(raw: u8) -> SysexDeviceId {
    SysexDeviceId::new(raw).unwrap()
}

const DEVICE: Recipient = Recipient::Device(SysexDeviceId::new(5).unwrap());

/// The XOR of the bytes of a framed message after `F0` up to the checksum: the spec's rule,
/// computed by the test.
fn xor(bytes: &[u8]) -> u8 {
    bytes[1..bytes.len() - 2].iter().fold(0, |acc, b| acc ^ b)
}

/// The message with its checksum byte (the one before `F7`) set.
fn with_checksum(mut bytes: Vec<u8>) -> Vec<u8> {
    let at = bytes.len() - 2;
    bytes[at] = xor(&bytes);
    bytes
}

/// A header is `F0 7E <device ID> 07 01 ss <type> <length> <NAME> F7`: the sender `ss`, four type
/// bytes, the length as four 7-bit bytes least significant first, and the name to `F7`.
#[test]
fn a_header_is_source_type_length_and_name() {
    // `MIDI`, 300 bytes (`2C 02 00 00`), `song.mid`.
    let bytes = [
        0xF0, 0x7E, 0x05, 0x07, 0x01, 0x02, 0x4D, 0x49, 0x44, 0x49, 0x2C, 0x02, 0x00, 0x00, 0x73,
        0x6F, 0x6E, 0x67, 0x2E, 0x6D, 0x69, 0x64, 0xF7,
    ];
    round_trips(
        &bytes,
        DEVICE,
        FileDump::Header(FileHeader {
            source: id(2),
            file_type: FileType::MIDI,
            length: U28::new(300).unwrap(),
            name: FileName::new("song.mid").unwrap(),
        }),
    );
    // The name may be omitted, and a length of zero says it is not known.
    let bare = [
        0xF0, 0x7E, 0x7F, 0x07, 0x01, 0x00, 0x42, 0x49, 0x4E, 0x20, 0x00, 0x00, 0x00, 0x00, 0xF7,
    ];
    round_trips(
        &bare,
        Recipient::AllCall,
        FileDump::Header(FileHeader {
            source: id(0),
            file_type: FileType::BINARY,
            length: U28::new(0).unwrap(),
            name: FileName::default(),
        }),
    );
    // The largest length, 28 bits, is four bytes of `7F`.
    let largest = [
        0xF0, 0x7E, 0x05, 0x07, 0x01, 0x01, 0x54, 0x45, 0x58, 0x54, 0x7F, 0x7F, 0x7F, 0x7F, 0xF7,
    ];
    round_trips(
        &largest,
        DEVICE,
        FileDump::Header(FileHeader {
            source: id(1),
            file_type: FileType::TEXT,
            length: U28::new((1 << 28) - 1).unwrap(),
            name: FileName::default(),
        }),
    );
}

/// "ss device ID of message source (7F "all-call" is NOT acceptable here)": a header or a request
/// from `7F` is no message.
#[test]
fn the_source_is_never_the_all_call() {
    let header = [
        0xF0, 0x7E, 0x05, 0x07, 0x01, 0x7F, 0x4D, 0x49, 0x44, 0x49, 0x00, 0x00, 0x00, 0x00, 0xF7,
    ];
    assert_eq!(parse(&header), UniversalRead::Malformed);
    let request = [
        0xF0, 0x7E, 0x05, 0x07, 0x03, 0x7F, 0x4D, 0x49, 0x44, 0x49, 0xF7,
    ];
    assert_eq!(parse(&request), UniversalRead::Malformed);
}

/// A request is `F0 7E <device ID> 07 03 ss <type> <NAME> F7`; the name may be omitted, which asks
/// for "whatever is currently loaded".
#[test]
fn a_request_is_source_type_and_name() {
    round_trips(
        &[
            0xF0, 0x7E, 0x05, 0x07, 0x03, 0x02, 0x54, 0x45, 0x58, 0x54, 0xF7,
        ],
        DEVICE,
        FileDump::Request(FileRequest {
            source: id(2),
            file_type: FileType::TEXT,
            name: FileName::default(),
        }),
    );
    round_trips(
        &[
            0xF0, 0x7E, 0x05, 0x07, 0x03, 0x02, 0x4D, 0x41, 0x43, 0x20, 0x61, 0x3A, 0x62, 0xF7,
        ],
        DEVICE,
        FileDump::Request(FileRequest {
            source: id(2),
            file_type: FileType::MACINTOSH,
            name: FileName::new("a:b").unwrap(),
        }),
    );
}

/// The recommended types are four ASCII bytes: `MIDI`, `MIEX`, `ESEQ`, `TEXT`, `BIN ` and `MAC `.
#[test]
fn the_recommended_types_are_four_ascii_bytes() {
    let text = |file_type: FileType| file_type.bytes().map(|b| b.get());
    assert_eq!(text(FileType::MIDI), *b"MIDI");
    assert_eq!(text(FileType::MIDI_EX), *b"MIEX");
    assert_eq!(text(FileType::ESEQ), *b"ESEQ");
    assert_eq!(text(FileType::TEXT), *b"TEXT");
    assert_eq!(text(FileType::BINARY), *b"BIN ");
    assert_eq!(text(FileType::MACINTOSH), *b"MAC ");
    // Another type is the sender's to use when "the receiver will recognize it".
    let other = FileType::new([u7(0x41), u7(0x42), u7(0x43), u7(0x44)]);
    assert_eq!(text(other), *b"ABCD");
}

/// "The filename may contain only printable ASCII characters (20H through 7EH)": the name type
/// refuses anything else, and a message with another byte in its name is malformed.
#[test]
fn a_name_is_printable_ascii() {
    assert_eq!(FileName::new("a\u{1F}b"), Err(FileNameError::NotPrintable));
    assert_eq!(FileName::new("a\u{7F}"), Err(FileNameError::NotPrintable));
    assert_eq!(FileName::new("é"), Err(FileNameError::NotPrintable));
    assert_eq!(FileName::new(" ~").unwrap().as_str(), " ~");
    assert!(FileName::new(&"a".repeat(FILE_NAME_MAX_BYTES)).is_ok());
    assert_eq!(
        FileName::new(&"a".repeat(FILE_NAME_MAX_BYTES + 1)),
        Err(FileNameError::TooLong)
    );
    for byte in [0x00, 0x1F, 0x7F] {
        let request = [
            0xF0, 0x7E, 0x05, 0x07, 0x03, 0x02, 0x54, 0x45, 0x58, 0x54, 0x61, byte, 0xF7,
        ];
        assert_eq!(parse(&request), UniversalRead::Malformed, "{byte:02X}");
    }
    // A name past the crate's bound is malformed as well.
    let mut long = vec![0xF0, 0x7E, 0x05, 0x07, 0x03, 0x02, 0x54, 0x45, 0x58, 0x54];
    long.extend(std::iter::repeat_n(0x61, FILE_NAME_MAX_BYTES + 1));
    long.push(0xF7);
    assert_eq!(parse(&long), UniversalRead::Malformed);
}

/// The 7-bit-izing of the spec's own example: the three bytes `AAAAaaaa BBBBbbbb CCCCcccc` are
/// sent as `0ABC0000 0AAAaaaa 0BBBbbbb 0CCCcccc`. Here `81 02 FF` are `50 01 02 7F`; the byte count
/// is the four encoded bytes less one, and the checksum is the XOR of every byte after `F0`.
#[test]
fn a_short_group_has_its_sign_bits_in_the_top_bits_of_its_first_byte() {
    let packet = FileDataPacket::new(u7(0), &[0x81, 0x02, 0xFF]).unwrap();
    let bytes = [
        0xF0, 0x7E, 0x05, 0x07, 0x02, 0x00, 0x03, 0x50, 0x01, 0x02, 0x7F, 0x51, 0xF7,
    ];
    round_trips(&bytes, DEVICE, FileDump::Packet(packet));
    assert_eq!(xor(&bytes), 0x51);
    assert_eq!(packet.data(), [0x81, 0x02, 0xFF]);
    assert_eq!(packet.number().get(), 0);
}

/// Seven stored bytes are one group of eight: the sign bits `0ABCDEFG` first, then the low seven
/// bits of each byte. Eight stored bytes are a second group of a sign byte and one byte.
#[test]
fn a_full_group_is_the_sign_bits_then_seven_low_parts() {
    let data = [0x80, 0x01, 0x82, 0x03, 0x84, 0x05, 0x86];
    // A, C, E, G have their sign bit set: 1010101 is `55`.
    let encoded = [0x55, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06];
    let mut bytes = vec![0xF0, 0x7E, 0x05, 0x07, 0x02, 0x7F, 0x07];
    bytes.extend(encoded);
    bytes.extend([0x00, 0xF7]);
    let bytes = with_checksum(bytes);
    round_trips(
        &bytes,
        DEVICE,
        FileDump::Packet(FileDataPacket::new(u7(0x7F), &data).unwrap()),
    );
    // Eight bytes: the eighth, `C3`, is a group of its own: sign `40`, low `43`.
    let mut eight = data.to_vec();
    eight.push(0xC3);
    let mut bytes = vec![0xF0, 0x7E, 0x05, 0x07, 0x02, 0x01, 0x09];
    bytes.extend(encoded);
    bytes.extend([0x40, 0x43, 0x00, 0xF7]);
    let bytes = with_checksum(bytes);
    round_trips(
        &bytes,
        DEVICE,
        FileDump::Packet(FileDataPacket::new(u7(1), &eight).unwrap()),
    );
}

/// "The total size of a data packet ... 137 bytes maximum": 112 stored bytes are sixteen groups
/// of eight, 128 encoded bytes with a byte count of 127.
#[test]
fn the_longest_packet_is_137_bytes() {
    let data: Vec<u8> = (0..FILE_PACKET_MAX_BYTES as u32)
        .map(|n| (n * 37 + 5) as u8)
        .collect();
    let packet = FileDataPacket::new(u7(3), &data).unwrap();
    let bytes = framed(DEVICE, Universal::FileDump(FileDump::Packet(packet)));
    assert_eq!(bytes.len(), 137);
    assert_eq!(bytes[6], 127);
    assert_eq!(bytes[bytes.len() - 2], xor(&bytes));
    assert_eq!(
        parse(&bytes),
        UniversalRead::Universal(Addressed {
            destination: DEVICE,
            message: Universal::FileDump(FileDump::Packet(packet)),
        })
    );
    assert_eq!(
        FileDataPacket::new(u7(0), &data[..FILE_PACKET_MAX_BYTES - 1]).map(|p| p.data().len()),
        Ok(111)
    );
    assert_eq!(
        FileDataPacket::new(u7(0), &[0; FILE_PACKET_MAX_BYTES + 1]),
        Err(FileDataPacketError::TooLong)
    );
    assert_eq!(
        FileDataPacket::new(u7(0), &[]),
        Err(FileDataPacketError::Empty)
    );
}

/// The checksum is the XOR of every byte after `F0` up to it: a packet whose checksum is another
/// value is a `BadChecksum` naming the value it should be.
#[test]
fn a_bad_checksum_is_named() {
    let mut bytes = vec![
        0xF0, 0x7E, 0x05, 0x07, 0x02, 0x00, 0x03, 0x50, 0x01, 0x02, 0x7F, 0x51, 0xF7,
    ];
    assert!(matches!(parse(&bytes), UniversalRead::Universal(_)));
    bytes[11] = 0x52;
    assert_eq!(
        parse(&bytes),
        UniversalRead::BadChecksum(BadChecksum {
            destination: DEVICE,
            expected: Checksum::Xor(u7(0x51)),
            found: Checksum::Xor(u7(0x52)),
        })
    );
}

/// "<byte count> ... number of encoded data bytes minus one": a count that is not the bytes
/// present, or a sign byte with no byte after it, is malformed.
#[test]
fn a_packet_whose_count_or_groups_are_wrong_is_malformed() {
    // Count 4 for the four encoded bytes present.
    let cut = |count: u8, body: &[u8]| {
        let mut bytes = vec![0xF0, 0x7E, 0x05, 0x07, 0x02, 0x00, count];
        bytes.extend_from_slice(body);
        bytes.extend([0x00, 0xF7]);
        with_checksum(bytes)
    };
    for count in [2, 4] {
        assert_eq!(
            parse(&cut(count, &[0x50, 0x01, 0x02, 0x7F])),
            UniversalRead::Malformed,
            "count {count}"
        );
    }
    // Nine encoded bytes: a full group and a sign byte alone, which holds no byte.
    assert_eq!(
        parse(&cut(8, &[0x00, 1, 2, 3, 4, 5, 6, 7, 0x00])),
        UniversalRead::Malformed
    );
    // One encoded byte, a sign byte alone.
    assert_eq!(parse(&cut(0, &[0x00])), UniversalRead::Malformed);
}

/// A File Dump transfer is answered with the generic handshaking flags: an ACK to a header, a
/// Wait, a Cancel, a NAK of a packet and the EOF that ends the file (`7B`). They are the Sample
/// Dump Standard's, since their bytes are the same.
#[test]
fn a_transfer_is_answered_with_the_generic_handshake() {
    for (flag, kind) in [
        (0x7F, HandshakeKind::Ack),
        (0x7E, HandshakeKind::Nak),
        (0x7D, HandshakeKind::Cancel),
        (0x7C, HandshakeKind::Wait),
        (0x7B, HandshakeKind::EndOfFile),
    ] {
        let bytes = [0xF0, 0x7E, 0x05, flag, 0x2A, 0xF7];
        assert_eq!(
            parse(&bytes),
            UniversalRead::Universal(Addressed {
                destination: DEVICE,
                message: Universal::SampleDump(SampleDump::Handshake(Handshake {
                    kind,
                    packet: u7(0x2A),
                })),
            }),
            "{flag:02X}"
        );
    }
}

/// A sub-ID#2 past `03` is not File Dump; one cut after `07` is malformed.
#[test]
fn what_file_dump_does_not_read() {
    assert_eq!(
        parse(&[0xF0, 0x7E, 0x05, 0x07, 0x04, 0x02, 0xF7]),
        UniversalRead::Unrecognized
    );
    for cut in [
        &[0xF0, 0x7E, 0x05, 0x07, 0xF7][..],
        &[0xF0, 0x7E, 0x05, 0x07, 0x01, 0x02, 0x4D, 0x49, 0xF7],
        &[0xF0, 0x7E, 0x05, 0x07, 0x03, 0x02, 0x4D, 0xF7],
        &[0xF0, 0x7E, 0x05, 0x07, 0x02, 0x00, 0xF7],
    ] {
        assert_eq!(parse(cut), UniversalRead::Malformed, "{cut:02X?}");
    }
    // Bytes after a packet's checksum.
    let long = vec![
        0xF0, 0x7E, 0x05, 0x07, 0x02, 0x00, 0x03, 0x50, 0x01, 0x02, 0x7F, 0x51, 0x00, 0xF7,
    ];
    assert_eq!(parse(&long), UniversalRead::Malformed);
}

mod properties {
    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed};

    fn config() -> Config {
        Config {
            cases: 512,
            failure_persistence: None,
            rng_seed: RngSeed::Fixed(0x4644_0000_0001),
            ..Config::default()
        }
    }

    fn source() -> impl Strategy<Value = SysexDeviceId> {
        (0u8..0x7F).prop_map(id)
    }

    fn file_type() -> impl Strategy<Value = FileType> {
        prop::array::uniform4(0u8..128).prop_map(|bytes| FileType::new(bytes.map(u7)))
    }

    fn name() -> impl Strategy<Value = FileName> {
        proptest::collection::vec(0x20u8..=0x7E, 0..=FILE_NAME_MAX_BYTES)
            .prop_map(|bytes| FileName::new(std::str::from_utf8(&bytes).unwrap()).unwrap())
    }

    fn message() -> impl Strategy<Value = FileDump> {
        prop_oneof![
            (source(), file_type(), 0u32..1 << 28, name()).prop_map(
                |(source, file_type, length, name)| FileDump::Header(FileHeader {
                    source,
                    file_type,
                    length: U28::new(length).unwrap(),
                    name,
                })
            ),
            (source(), file_type(), name()).prop_map(|(source, file_type, name)| {
                FileDump::Request(FileRequest {
                    source,
                    file_type,
                    name,
                })
            }),
            (
                0u8..128,
                proptest::collection::vec(any::<u8>(), 1..=FILE_PACKET_MAX_BYTES)
            )
                .prop_map(|(number, data)| FileDump::Packet(
                    FileDataPacket::new(u7(number), &data).unwrap()
                )),
        ]
    }

    proptest! {
        #![proptest_config(config())]

        /// What is written reads back as the same message, to every kind of recipient, and a
        /// packet's bytes are 7-bit with the spec's size.
        #[test]
        fn a_written_message_reads_back(message in message(), device in 0u8..128) {
            let destination = Recipient::from(u7(device));
            let bytes = framed(destination, Universal::FileDump(message));
            prop_assert!(bytes.iter().skip(1).take(bytes.len() - 2).all(|b| *b < 0x80));
            if let FileDump::Packet(packet) = message {
                let groups = packet.data().len().div_ceil(7);
                prop_assert_eq!(bytes.len(), 9 + packet.data().len() + groups);
                prop_assert!(bytes.len() <= 137);
            }
            prop_assert_eq!(parse(&bytes), UniversalRead::Universal(Addressed {
                destination,
                message: Universal::FileDump(message),
            }));
        }
    }
}
