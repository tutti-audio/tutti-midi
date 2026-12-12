//! The MTC User Bits message (MIDI Time Code specification, "User Bits"):
//! `F0 7F <device ID> 01 02 u1 u2 u3 u4 u5 u6 u7 u8 u9 F7`, 15 bytes.

use tutti_midi_protocol::mtc_user_bits::MtcUserBits;
use tutti_midi_protocol::{
    Addressed, MtcRate, MtcTimeCode, Recipient, Universal, UniversalRead, read,
};
use tutti_ump::sysex::Sysex7Message;
use tutti_ump::{U4, U7};

fn parse(bytes: &[u8]) -> UniversalRead {
    read(Sysex7Message::try_from(bytes).expect("a framed message"))
}

fn framed(destination: Recipient, bits: MtcUserBits) -> Vec<u8> {
    let payload = Addressed {
        destination,
        message: Universal::MtcUserBits(bits),
    }
    .payload();
    let mut bytes = vec![0xF0];
    bytes.extend(payload.iter().map(|b| b.get()));
    bytes.push(0xF7);
    bytes
}

fn nibbles(raw: [u8; 8]) -> [U4; 8] {
    raw.map(|n| U4::new(n).unwrap())
}

/// The message is 15 bytes: `u1` to `u8` are Binary Groups 1 to 8 as `0000aaaa` to `0000hhhh`, and
/// `u9` is `000000ji`, `j` the flag of SMPTE bit 59 and `i` that of bit 43.
#[test]
fn the_message_is_eight_groups_and_two_flag_bits() {
    let bytes = [
        0xF0, 0x7F, 0x7F, 0x01, 0x02, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x02, 0xF7,
    ];
    assert_eq!(bytes.len(), 15);
    let expected = MtcUserBits {
        groups: nibbles([1, 2, 3, 4, 5, 6, 7, 8]),
        flag_1: true,
        flag_0: false,
    };
    assert_eq!(
        parse(&bytes),
        UniversalRead::Universal(Addressed {
            destination: Recipient::AllCall,
            message: Universal::MtcUserBits(expected),
        })
    );
    assert_eq!(framed(Recipient::AllCall, expected), bytes);
    // The four flag combinations are `u9` 0 to 3, `j` the higher bit.
    for (flags, (flag_1, flag_0)) in [(0, (false, false)), (1, (false, true)), (3, (true, true))] {
        let mut bytes = bytes;
        bytes[13] = flags;
        let bits = MtcUserBits {
            groups: nibbles([1, 2, 3, 4, 5, 6, 7, 8]),
            flag_1,
            flag_0,
        };
        assert_eq!(framed(Recipient::AllCall, bits), bytes, "{flags}");
        assert_eq!(
            parse(&bytes),
            UniversalRead::Universal(Addressed {
                destination: Recipient::AllCall,
                message: Universal::MtcUserBits(bits),
            })
        );
    }
}

/// "they should be reassembled as four 8-bit characters in the order: hhhhgggg ffffeeee ddddcccc
/// bbbbaaaa": groups 1 to 8 holding `1..8` are the characters `87 65 43 21`, and `TAKE` is
/// groups `5 4 B 4 1 4 4 5`.
#[test]
fn the_groups_reassemble_as_four_characters() {
    let bits = MtcUserBits {
        groups: nibbles([1, 2, 3, 4, 5, 6, 7, 8]),
        flag_1: false,
        flag_0: false,
    };
    assert_eq!(bits.characters(), [0x87, 0x65, 0x43, 0x21]);
    let take = MtcUserBits::from_characters(*b"TAKE");
    assert_eq!(take.groups, nibbles([5, 4, 0xB, 4, 1, 4, 4, 5]));
    assert_eq!(take.characters(), *b"TAKE");
    assert!(!take.flag_1 && !take.flag_0);
}

/// "u1 0000aaaa ... u9 000000ji": a byte with a bit set above those is malformed, as is a message
/// cut short or with a byte over.
#[test]
fn a_reserved_bit_or_a_wrong_length_is_malformed() {
    let good = [
        0xF0, 0x7F, 0x7F, 0x01, 0x02, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x02, 0xF7,
    ];
    for at in 5..13 {
        let mut bytes = good;
        bytes[at] |= 0x10;
        assert_eq!(parse(&bytes), UniversalRead::Malformed, "u{}", at - 4);
    }
    let mut flags = good;
    flags[13] = 0x04;
    assert_eq!(parse(&flags), UniversalRead::Malformed);
    assert_eq!(
        parse(&good[..13].iter().copied().chain([0xF7]).collect::<Vec<_>>()),
        UniversalRead::Malformed
    );
    let mut long = good.to_vec();
    long.insert(14, 0x00);
    assert_eq!(parse(&long), UniversalRead::Malformed);
    assert_eq!(
        parse(&[0xF0, 0x7F, 0x7F, 0x01, 0xF7]),
        UniversalRead::Malformed
    );
}

/// The User Bits (`01 02`) and the Full Message (`01 01`) share a sub-ID#1 and are read apart; a
/// sub-ID#2 past them is not read.
#[test]
fn the_full_message_is_not_the_user_bits() {
    let full = [0xF0, 0x7F, 0x7F, 0x01, 0x01, 0x61, 0x02, 0x03, 0x04, 0xF7];
    assert_eq!(
        parse(&full),
        UniversalRead::Universal(Addressed {
            destination: Recipient::AllCall,
            message: Universal::MtcFullMessage(
                MtcTimeCode::new(MtcRate::Fps30, 1, 2, 3, 4).unwrap()
            ),
        })
    );
    assert_eq!(
        parse(&[0xF0, 0x7F, 0x7F, 0x01, 0x03, 0xF7]),
        UniversalRead::Unrecognized
    );
}

mod properties {
    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed};

    proptest! {
        #![proptest_config(Config {
            cases: 512,
            failure_persistence: None,
            rng_seed: RngSeed::Fixed(0x5542_0000_0001),
            ..Config::default()
        })]

        /// What is written reads back as the same value, to every kind of recipient; and the
        /// characters of a value are the ones it was made from.
        #[test]
        fn a_written_message_reads_back(
            groups in prop::array::uniform8(0u8..16),
            flag_1 in any::<bool>(),
            flag_0 in any::<bool>(),
            device in 0u8..128,
        ) {
            let destination = Recipient::from(U7::new(device).unwrap());
            let bits = MtcUserBits { groups: nibbles(groups), flag_1, flag_0 };
            let bytes = framed(destination, bits);
            prop_assert_eq!(bytes.len(), 15);
            prop_assert_eq!(parse(&bytes), UniversalRead::Universal(Addressed {
                destination,
                message: Universal::MtcUserBits(bits),
            }));
            prop_assert_eq!(MtcUserBits::from_characters(bits.characters()).groups, bits.groups);
        }
    }
}
