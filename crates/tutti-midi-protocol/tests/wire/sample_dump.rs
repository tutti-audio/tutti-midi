//! The Sample Dump Standard (M1 pp.35 to 39), its loop point extensions (M1 pp.37 and 38) and
//! CA-019's extended header, extended loop points and sample names.

use tutti_midi_protocol::sample_dump::{
    ExtendedDumpHeader, ExtendedLoopTransmission, ExtendedLoopType, Handshake, HandshakeKind,
    LongSampleIndex, LoopNumber, LoopRequest, LoopTarget, LoopTransmission, SampleChannels,
    SampleDataPacket, SampleDump, SampleDumpHeader, SampleFormat, SampleIndex, SampleLoopType,
    SampleName, SamplePeriod, SampleRate, SampleText,
};
use tutti_midi_protocol::{
    Addressed, BadChecksum, Checksum, Recipient, SysexDeviceId, Universal, UniversalRead, read,
};
use tutti_ump::sysex::Sysex7Message;
use tutti_ump::{U7, U14, U28};

fn parse(bytes: &[u8]) -> UniversalRead {
    read(Sysex7Message::try_from(bytes).expect("a framed message"))
}

fn message(bytes: &[u8]) -> (Recipient, SampleDump) {
    match parse(bytes) {
        UniversalRead::Universal(Addressed {
            destination,
            message: Universal::SampleDump(message),
        }) => (destination, message),
        other => panic!("{other:02X?}"),
    }
}

fn framed(destination: Recipient, message: SampleDump) -> Vec<u8> {
    let payload = Addressed {
        destination,
        message: Universal::SampleDump(message),
    }
    .payload();
    let mut bytes = vec![0xF0];
    bytes.extend(payload.iter().map(|b| b.get()));
    bytes.push(0xF7);
    bytes
}

/// Reads `bytes` as the one message `expected`, to `destination`, and writes it back to `bytes`.
fn round_trips(bytes: &[u8], destination: Recipient, expected: SampleDump) {
    assert_eq!(message(bytes), (destination, expected), "{bytes:02X?}");
    assert_eq!(framed(destination, expected), bytes, "{expected:?}");
}

fn u7(raw: u8) -> U7 {
    U7::new(raw).unwrap()
}

fn u14(raw: u16) -> U14 {
    U14::new(raw).unwrap()
}

const DEVICE: Recipient = Recipient::Device(SysexDeviceId::new(5).unwrap());

/// M1 p.36: ACK, NAK, CANCEL, WAIT and EOF are `F0 7E <device ID> <7F|7E|7D|7C|7B> pp F7`.
#[test]
fn the_handshaking_flags_are_sub_ids_7b_to_7f_and_a_packet_number() {
    for (flag, kind) in [
        (0x7F, HandshakeKind::Ack),
        (0x7E, HandshakeKind::Nak),
        (0x7D, HandshakeKind::Cancel),
        (0x7C, HandshakeKind::Wait),
        (0x7B, HandshakeKind::EndOfFile),
    ] {
        let packet = u7(0x12);
        round_trips(
            &[0xF0, 0x7E, 0x05, flag, 0x12, 0xF7],
            DEVICE,
            SampleDump::Handshake(Handshake { kind, packet }),
        );
    }
    // The packet number is a data byte; the message has nothing else.
    assert_eq!(
        parse(&[0xF0, 0x7E, 0x05, 0x7F, 0xF7]),
        UniversalRead::Malformed
    );
    assert_eq!(
        parse(&[0xF0, 0x7E, 0x05, 0x7F, 0x00, 0x00, 0xF7]),
        UniversalRead::Malformed
    );
}

/// M1 p.37: the Dump Request is `F0 7E <device ID> 03 ss ss F7`, the sample LSB first.
#[test]
fn a_dump_request_is_the_sample_number_lsb_first() {
    round_trips(
        &[0xF0, 0x7E, 0x7F, 0x03, 0x01, 0x02, 0xF7],
        Recipient::AllCall,
        SampleDump::Request(u14(2 * 128 + 1)),
    );
}

/// M1 p.37: `01 ss ss ee ff ff ff gg gg gg hh hh hh ii ii ii jj`, each count LSB first: the
/// period 22675 ns (44.1 kHz) is `13 31 01`, 100000 words `20 0D 06`.
#[test]
fn the_dump_header_is_the_format_period_length_and_sustain_loop() {
    round_trips(
        &[
            0xF0, 0x7E, 0x7F, 0x01, 0x2C, 0x02, 0x10, 0x13, 0x31, 0x01, 0x20, 0x0D, 0x06, 0x68,
            0x07, 0x00, 0x1F, 0x0D, 0x06, 0x01, 0xF7,
        ],
        Recipient::AllCall,
        SampleDump::Header(SampleDumpHeader {
            sample: u14(300),
            format: SampleFormat::new(16).unwrap(),
            period: SamplePeriod::new(22_675).unwrap(),
            length: SampleIndex::new(100_000).unwrap(),
            loop_start: SampleIndex::new(1_000).unwrap(),
            loop_end: SampleIndex::new(99_999).unwrap(),
            loop_type: SampleLoopType::BackwardForward,
        }),
    );
}

/// M1 p.37: the format is 8 to 28 bits, the loop type `00`, `01` or `7F`.
#[test]
fn a_header_out_of_range_is_malformed() {
    let header = |format: u8, loop_type: u8| {
        let mut bytes = vec![0xF0, 0x7E, 0x7F, 0x01, 0x00, 0x00, format];
        bytes.extend([0u8; 12]);
        bytes.extend([loop_type, 0xF7]);
        bytes
    };
    for (format, loop_type, ok) in [
        (8, 0x00, true),
        (28, 0x7F, true),
        (7, 0x00, false),
        (29, 0x00, false),
        (16, 0x02, false),
    ] {
        let read = parse(&header(format, loop_type));
        assert_eq!(
            matches!(read, UniversalRead::Universal(_)),
            ok,
            "{format} {loop_type}"
        );
        if !ok {
            assert_eq!(read, UniversalRead::Malformed);
        }
    }
    assert_eq!(
        parse(&[0xF0, 0x7E, 0x7F, 0x01, 0, 0, 16, 0xF7]),
        UniversalRead::Malformed
    );
}

fn packet_bytes(number: u8, data: &[u8; 120], checksum: u8) -> Vec<u8> {
    let mut bytes = vec![0xF0, 0x7E, 0x7F, 0x02, number];
    bytes.extend_from_slice(data);
    bytes.push(checksum);
    bytes.push(0xF7);
    bytes
}

/// M1 p.37: `F0 7E <device ID> 02 kk <120 bytes> ll F7` is 127 bytes, `ll` the XOR of `7E
/// <device ID> 02 kk <120 bytes>`: for packet 5 of the bytes 0 to 119 to every device it is `06`.
#[test]
fn a_data_packet_is_127_bytes_with_an_xor_checksum() {
    let data: [u8; 120] = std::array::from_fn(|i| i as u8);
    let bytes = packet_bytes(5, &data, 0x06);
    assert_eq!(bytes.len(), 127);
    let mut packet = SampleDataPacket::new(u7(5));
    packet.data = data.map(u7);
    round_trips(&bytes, Recipient::AllCall, SampleDump::Packet(packet));
    // A checksum that does not hold is no message: `BadChecksum` says what it should be.
    assert_eq!(
        parse(&packet_bytes(5, &data, 0x07)),
        UniversalRead::BadChecksum(BadChecksum {
            destination: Recipient::AllCall,
            expected: Checksum::Xor(u7(0x06)),
            found: Checksum::Xor(u7(0x07)),
        })
    );
    // 119 or 121 data bytes are not a packet.
    let mut short = bytes.clone();
    short.remove(10);
    assert_eq!(parse(&short), UniversalRead::Malformed);
    let mut long = bytes;
    long.insert(10, 0x00);
    assert_eq!(parse(&long), UniversalRead::Malformed);
}

/// M1 p.39: "the sample word FFFH would be sent as 01111111B 01111100B": a 12-bit word is two
/// bytes, left-justified; 8 to 14 bits are 60 words a packet, 15 to 21 are 40 and 22 to 28 are 30.
#[test]
fn a_word_is_left_justified_in_two_three_or_four_bytes() {
    let twelve = SampleFormat::new(12).unwrap();
    let mut packet = SampleDataPacket::new(u7(0));
    assert!(packet.set_word(twelve, 0, 0xFFF));
    assert_eq!(packet.data[0].get(), 0x7F);
    assert_eq!(packet.data[1].get(), 0x7C);
    assert_eq!(packet.word(twelve, 0), Some(0xFFF));
    // A word past the format's bits, and a word past the packet's words, are refused.
    assert!(!packet.set_word(twelve, 0, 0x1000));
    assert!(!packet.set_word(twelve, 60, 0));
    assert_eq!(packet.word(twelve, 60), None);
    for (bits, bytes, words) in [
        (8, 2, 60),
        (14, 2, 60),
        (15, 3, 40),
        (21, 3, 40),
        (22, 4, 30),
        (28, 4, 30),
    ] {
        let format = SampleFormat::new(bits).unwrap();
        assert_eq!(
            (format.bytes_per_word(), format.words_per_packet()),
            (bytes, words),
            "{bits}"
        );
    }
    // The 28-bit full positive word is `7F 7F 7F 70`, and the last word of a 3-byte format is at
    // bytes 117 to 119.
    let top = SampleFormat::new(28).unwrap();
    assert!(packet.set_word(top, 29, 0x0FFF_FFFF));
    assert_eq!(
        packet.data[116..120]
            .iter()
            .map(|b| b.get())
            .collect::<Vec<_>>(),
        [0x7F, 0x7F, 0x7F, 0x7F]
    );
    let twenty_one = SampleFormat::new(21).unwrap();
    assert!(packet.set_word(twenty_one, 39, 0x1F_FFFF));
    assert_eq!(packet.word(twenty_one, 39), Some(0x1F_FFFF));
}

/// M1 p.37: the Loop Point Transmission is 17 bytes, `05 01 ss ss bb bb cc dd dd dd ee ee ee`,
/// the Loop Points Request 10, `05 02 ss ss bb bb`; loop `00 00` is the sustain loop and `7F 7F`
/// all loops.
#[test]
fn the_loop_point_messages_are_17_and_10_bytes() {
    let bytes = [
        0xF0, 0x7E, 0x05, 0x05, 0x01, 0x03, 0x00, 0x02, 0x00, 0x01, 0x10, 0x00, 0x00, 0x20, 0x00,
        0x00, 0xF7,
    ];
    assert_eq!(bytes.len(), 17);
    round_trips(
        &bytes,
        DEVICE,
        SampleDump::LoopPoint(LoopTransmission {
            sample: u14(3),
            target: LoopTarget::Loop(LoopNumber::new(2).unwrap()),
            loop_type: SampleLoopType::BackwardForward,
            start: SampleIndex::new(16).unwrap(),
            end: SampleIndex::new(32).unwrap(),
        }),
    );
    let request = [0xF0, 0x7E, 0x05, 0x05, 0x02, 0x03, 0x00, 0x7F, 0x7F, 0xF7];
    assert_eq!(request.len(), 10);
    round_trips(
        &request,
        DEVICE,
        SampleDump::LoopRequest(LoopRequest {
            sample: u14(3),
            target: LoopTarget::All,
        }),
    );
    let sustain = [0xF0, 0x7E, 0x05, 0x05, 0x02, 0x03, 0x00, 0x00, 0x00, 0xF7];
    let (_, SampleDump::LoopRequest(sustain)) = message(&sustain) else {
        panic!()
    };
    assert_eq!(
        sustain.target,
        LoopTarget::Loop(LoopNumber::new(0).unwrap())
    );
    // `7F 7F` in a transmission deletes all loops; the message keeps its other fields.
    let delete = [
        0xF0, 0x7E, 0x05, 0x05, 0x01, 0x03, 0x00, 0x7F, 0x7F, 0x7F, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0xF7,
    ];
    let (_, SampleDump::LoopPoint(delete)) = message(&delete) else {
        panic!()
    };
    assert_eq!(delete.target, LoopTarget::All);
    assert_eq!(delete.loop_type, SampleLoopType::Off);
    assert!(LoopNumber::new(0x3FFF).is_none());
}

/// CA-019: the Sample Name Request is `F0 7E 01 05 04 00 01 F7` (sample 1 in the spec's own
/// example, LSB first), and the Transmission `F0 7E 01 05 03 00 01 00 0B <name> F7` with the
/// default empty language tag.
#[test]
fn the_sample_name_messages_follow_the_ca19_examples() {
    let to_one = Recipient::Device(SysexDeviceId::new(1).unwrap());
    round_trips(
        &[0xF0, 0x7E, 0x01, 0x05, 0x04, 0x00, 0x01, 0xF7],
        to_one,
        SampleDump::NameRequest(u14(128)),
    );
    let mut transmit = vec![0xF0, 0x7E, 0x01, 0x05, 0x03, 0x00, 0x01, 0x00, 0x0B];
    transmit.extend_from_slice(b"Test Sample");
    transmit.push(0xF7);
    round_trips(
        &transmit,
        to_one,
        SampleDump::Name(SampleName {
            sample: u14(128),
            tag: SampleText::empty(),
            name: SampleText::new(b"Test Sample").unwrap(),
        }),
    );
    let mut renamed = vec![0xF0, 0x7E, 0x01, 0x05, 0x03, 0x00, 0x01, 0x00, 0x0E];
    renamed.extend_from_slice(b"Renamed Sample");
    renamed.push(0xF7);
    let (_, SampleDump::Name(name)) = message(&renamed) else {
        panic!()
    };
    assert_eq!(name.name.as_slice().len(), 14);
    // A tag of two bytes and a name of the most, 127.
    let long = [b'x'; 127];
    let both = SampleDump::Name(SampleName {
        sample: u14(1),
        tag: SampleText::new(b"en").unwrap(),
        name: SampleText::new(&long).unwrap(),
    });
    let bytes = framed(Recipient::AllCall, both);
    assert_eq!(&bytes[4..11], [0x03, 0x01, 0x00, 0x02, b'e', b'n', 0x7F]);
    assert_eq!(message(&bytes).1, both);
    assert!(SampleText::new(&[b'x'; 128]).is_none());
    assert!(SampleText::new(&[0x80]).is_none());
    // The name is as long as its length byte says.
    assert_eq!(
        parse(&[0xF0, 0x7E, 0x01, 0x05, 0x03, 0, 0, 0, 0x02, b'a', 0xF7]),
        UniversalRead::Malformed
    );
}

/// CA-019: `05 05 ss ss ee ff*4 gg*4 hh*5 ii*5 jj*5 kk ll`: the rate 48000 Hz is `00 77 02 00`,
/// a length of 2^32 words `00 00 00 00 10`, the largest loop end 35 bits of ones.
#[test]
fn the_extended_header_has_a_fixed_point_rate_and_35_bit_lengths() {
    let mut bytes = vec![0xF0, 0x7E, 0x7F, 0x05, 0x05, 0x01, 0x00, 0x18];
    bytes.extend([0x00, 0x77, 0x02, 0x00]);
    bytes.extend([0x00; 4]);
    bytes.extend([0x00, 0x00, 0x00, 0x00, 0x10]);
    bytes.extend([0x0A, 0x00, 0x00, 0x00, 0x00]);
    bytes.extend([0x7F; 5]);
    bytes.extend([0x41, 0x02, 0xF7]);
    round_trips(
        &bytes,
        Recipient::AllCall,
        SampleDump::ExtendedHeader(ExtendedDumpHeader {
            sample: u14(1),
            format: SampleFormat::new(24).unwrap(),
            rate: SampleRate {
                integer: U28::new(48_000).unwrap(),
                fraction: U28::new(0).unwrap(),
            },
            length: LongSampleIndex::new(1 << 32).unwrap(),
            loop_start: LongSampleIndex::new(10).unwrap(),
            loop_end: LongSampleIndex::new((1 << 35) - 1).unwrap(),
            loop_type: ExtendedLoopType::BackwardBidirectional,
            channels: SampleChannels::new(2).unwrap(),
        }),
    );
    // "If the number of audio channels is 0 this should be considered an error condition."
    let mut no_channels = bytes.clone();
    no_channels[bytes.len() - 2] = 0;
    assert_eq!(parse(&no_channels), UniversalRead::Malformed);
    assert!(LongSampleIndex::new(1 << 35).is_none());
}

/// `05 06` for sample 1, loop 4, of type `code`, from address 1 to address 2, to device 5.
fn extended_loop(code: u8) -> Vec<u8> {
    let mut bytes = vec![0xF0, 0x7E, 0x05, 0x05, 0x06, 0x01, 0x00, 0x04, 0x00, code];
    bytes.extend([0x01, 0x00, 0x00, 0x00, 0x00]);
    bytes.extend([0x02, 0x00, 0x00, 0x00, 0x00]);
    bytes.push(0xF7);
    bytes
}

/// CA-019: the extended loop types `00 01 02 03 40 41 42 43 7E 7F`, and the extended loop point
/// messages `05 06 ss ss bb bb cc dd*5 ee*5` and `05 07 ss ss bb bb`.
#[test]
fn the_extended_loop_messages_take_the_ca19_loop_types() {
    use ExtendedLoopType::*;
    for (code, kind) in [
        (0x00, Forward),
        (0x01, ForwardBidirectional),
        (0x02, ForwardWithRelease),
        (0x03, ForwardBidirectionalWithRelease),
        (0x40, Backward),
        (0x41, BackwardBidirectional),
        (0x42, BackwardWithRelease),
        (0x43, BackwardBidirectionalWithRelease),
        (0x7E, BackwardOneShot),
        (0x7F, ForwardOneShot),
    ] {
        let bytes = extended_loop(code);
        round_trips(
            &bytes,
            DEVICE,
            SampleDump::ExtendedLoopPoint(ExtendedLoopTransmission {
                sample: u14(1),
                target: LoopTarget::Loop(LoopNumber::new(4).unwrap()),
                loop_type: kind,
                start: LongSampleIndex::new(1).unwrap(),
                end: LongSampleIndex::new(2).unwrap(),
            }),
        );
    }
    round_trips(
        &[0xF0, 0x7E, 0x05, 0x05, 0x07, 0x01, 0x00, 0x7F, 0x7F, 0xF7],
        DEVICE,
        SampleDump::ExtendedLoopRequest(LoopRequest {
            sample: u14(1),
            target: LoopTarget::All,
        }),
    );
    assert_eq!(parse(&extended_loop(0x04)), UniversalRead::Malformed);
}

/// What the Sample Dump family does not read: the sub-ID#2 of `05` past `07`, MIDI-CI (`0D`),
/// the reserved `7A`; a message cut inside a read sub-ID is malformed.
#[test]
fn what_the_family_does_not_read_is_unrecognized() {
    for bytes in [
        &[0xF0, 0x7E, 0x7F, 0x05, 0x08, 0x00, 0x00, 0xF7][..],
        &[0xF0, 0x7E, 0x7F, 0x05, 0x00, 0xF7],
        &[0xF0, 0x7E, 0x7F, 0x0D, 0x70, 0xF7],
        &[0xF0, 0x7E, 0x7F, 0x7A, 0x00, 0xF7],
    ] {
        assert_eq!(parse(bytes), UniversalRead::Unrecognized, "{bytes:02X?}");
    }
    assert_eq!(
        parse(&[0xF0, 0x7E, 0x7F, 0x05, 0xF7]),
        UniversalRead::Malformed
    );
    assert_eq!(
        parse(&[0xF0, 0x7E, 0x7F, 0x03, 0x01, 0xF7]),
        UniversalRead::Malformed
    );
}

mod properties {
    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed};

    fn config() -> Config {
        Config {
            cases: 512,
            failure_persistence: None,
            rng_seed: RngSeed::Fixed(0x5344_5300_0001),
            ..Config::default()
        }
    }

    fn u14s() -> impl Strategy<Value = U14> {
        (0u16..0x4000).prop_map(u14)
    }

    fn index() -> impl Strategy<Value = SampleIndex> {
        (0u32..1 << 21).prop_map(|raw| SampleIndex::new(raw).unwrap())
    }

    fn long_index() -> impl Strategy<Value = LongSampleIndex> {
        (0u64..1 << 35).prop_map(|raw| LongSampleIndex::new(raw).unwrap())
    }

    fn format() -> impl Strategy<Value = SampleFormat> {
        (8u8..=28).prop_map(|bits| SampleFormat::new(bits).unwrap())
    }

    fn target() -> impl Strategy<Value = LoopTarget> {
        prop_oneof![
            Just(LoopTarget::All),
            (0u16..0x3FFF).prop_map(|n| LoopTarget::Loop(LoopNumber::new(n).unwrap())),
        ]
    }

    fn loop_type() -> impl Strategy<Value = SampleLoopType> {
        prop::sample::select(vec![
            SampleLoopType::Forward,
            SampleLoopType::BackwardForward,
            SampleLoopType::Off,
        ])
    }

    fn extended_type() -> impl Strategy<Value = ExtendedLoopType> {
        prop::sample::select(vec![
            ExtendedLoopType::Forward,
            ExtendedLoopType::ForwardBidirectionalWithRelease,
            ExtendedLoopType::BackwardWithRelease,
            ExtendedLoopType::BackwardOneShot,
            ExtendedLoopType::ForwardOneShot,
        ])
    }

    fn text() -> impl Strategy<Value = SampleText> {
        proptest::collection::vec(0u8..128, 0..=127)
            .prop_map(|bytes| SampleText::new(&bytes).unwrap())
    }

    fn message() -> impl Strategy<Value = SampleDump> {
        prop_oneof![
            (
                u14s(),
                format(),
                (0u32..1 << 21),
                index(),
                index(),
                index(),
                loop_type()
            )
                .prop_map(
                    |(sample, format, period, length, loop_start, loop_end, loop_type)| {
                        SampleDump::Header(SampleDumpHeader {
                            sample,
                            format,
                            period: SamplePeriod::new(period).unwrap(),
                            length,
                            loop_start,
                            loop_end,
                            loop_type,
                        })
                    }
                ),
            (0u8..128, proptest::collection::vec(0u8..128, 120)).prop_map(|(number, data)| {
                let mut packet = SampleDataPacket::new(u7(number));
                for (slot, byte) in packet.data.iter_mut().zip(data) {
                    *slot = u7(byte);
                }
                SampleDump::Packet(packet)
            }),
            u14s().prop_map(SampleDump::Request),
            (
                prop::sample::select(vec![
                    HandshakeKind::Ack,
                    HandshakeKind::Nak,
                    HandshakeKind::Cancel,
                    HandshakeKind::Wait,
                    HandshakeKind::EndOfFile,
                ]),
                0u8..128
            )
                .prop_map(|(kind, packet)| SampleDump::Handshake(Handshake {
                    kind,
                    packet: u7(packet)
                })),
            (u14s(), target(), loop_type(), index(), index()).prop_map(
                |(sample, target, loop_type, start, end)| {
                    SampleDump::LoopPoint(LoopTransmission {
                        sample,
                        target,
                        loop_type,
                        start,
                        end,
                    })
                }
            ),
            (u14s(), target()).prop_map(|(sample, target)| SampleDump::LoopRequest(LoopRequest {
                sample,
                target
            })),
            (u14s(), text(), text()).prop_map(|(sample, tag, name)| SampleDump::Name(SampleName {
                sample,
                tag,
                name
            })),
            u14s().prop_map(SampleDump::NameRequest),
            (
                u14s(),
                format(),
                (0u32..1 << 28, 0u32..1 << 28),
                (long_index(), long_index(), long_index()),
                extended_type(),
                1u8..128
            )
                .prop_map(
                    |(
                        sample,
                        format,
                        (integer, fraction),
                        (length, loop_start, loop_end),
                        loop_type,
                        channels,
                    )| {
                        SampleDump::ExtendedHeader(ExtendedDumpHeader {
                            sample,
                            format,
                            rate: SampleRate {
                                integer: U28::new(integer).unwrap(),
                                fraction: U28::new(fraction).unwrap(),
                            },
                            length,
                            loop_start,
                            loop_end,
                            loop_type,
                            channels: SampleChannels::new(channels).unwrap(),
                        })
                    }
                ),
            (
                u14s(),
                target(),
                extended_type(),
                long_index(),
                long_index()
            )
                .prop_map(|(sample, target, loop_type, start, end)| {
                    SampleDump::ExtendedLoopPoint(ExtendedLoopTransmission {
                        sample,
                        target,
                        loop_type,
                        start,
                        end,
                    })
                }),
            (u14s(), target()).prop_map(|(sample, target)| SampleDump::ExtendedLoopRequest(
                LoopRequest { sample, target }
            )),
        ]
    }

    proptest! {
        #![proptest_config(config())]

        /// What is written reads back as the same message, to every kind of recipient: a data
        /// packet's checksum is the writer's and the reader's to agree on.
        #[test]
        fn a_written_message_reads_back(message in message(), device in 0u8..128) {
            let destination = Recipient::from(u7(device));
            prop_assert_eq!(parse(&framed(destination, message)), UniversalRead::Universal(Addressed {
                destination,
                message: Universal::SampleDump(message),
            }));
        }
    }
}

/// The ranges the text gives: format 8 to 28, 21-bit period and index, 35-bit long index,
/// channels 1 to 127.
#[test]
fn the_sample_dump_ranges_refuse_what_the_wire_cannot_hold() {
    assert!(SampleFormat::new(7).is_none() && SampleFormat::new(29).is_none());
    assert!(SamplePeriod::new((1 << 21) - 1).is_some() && SamplePeriod::new(1 << 21).is_none());
    assert!(SampleIndex::new((1 << 21) - 1).is_some() && SampleIndex::new(1 << 21).is_none());
    assert!(SampleChannels::new(0).is_none() && SampleChannels::new(128).is_none());
    assert!(LoopNumber::new(0x3FFE).is_some() && LoopNumber::new(0x3FFF).is_none());
}
