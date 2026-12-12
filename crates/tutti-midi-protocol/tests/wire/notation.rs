//! Notation Information (M1 pp.54 to 56): the Bar Number and the Time Signature.

use tutti_midi_protocol::notation::{
    BarNumber, CountInBar, MAX_ADDITIONAL_PAIRS, MeterPair, Notation, NotationTimeSignature,
    SignatureTiming, SongBar,
};
use tutti_midi_protocol::{Addressed, Recipient, Universal, UniversalRead, read};
use tutti_music::TimeSignature;
use tutti_ump::sysex::Sysex7Message;
use tutti_ump::{U7, U14};

fn parse(bytes: &[u8]) -> UniversalRead {
    read(Sysex7Message::try_from(bytes).expect("a framed message"))
}

fn message(bytes: &[u8]) -> (Recipient, Notation) {
    match parse(bytes) {
        UniversalRead::Universal(Addressed {
            destination,
            message: Universal::Notation(message),
        }) => (destination, message),
        other => panic!("{other:02X?}"),
    }
}

fn framed(destination: Recipient, message: Notation) -> Vec<u8> {
    let payload = Addressed {
        destination,
        message: Universal::Notation(message),
    }
    .payload();
    let mut bytes = vec![0xF0];
    bytes.extend(payload.iter().map(|b| b.get()));
    bytes.push(0xF7);
    bytes
}

fn u7(raw: u8) -> U7 {
    U7::new(raw).unwrap()
}

fn pair(numerator: u8, denominator: u8) -> MeterPair {
    MeterPair {
        numerator: u7(numerator),
        denominator: u7(denominator),
    }
}

/// M1 p.54: `F0 7F <device ID> 03 01 aa aa F7`, `aa aa` LSB first: `00 40` is not running,
/// `01 40` to `00 00` the count-in (`00 00` its last bar), `01 00` to `7E 3F` the bars of the
/// song and `7F 3F` running with the bar unknown.
#[test]
fn the_bar_number_has_its_four_ranges() {
    let bar = |lsb: u8, msb: u8| {
        let bytes = [0xF0, 0x7F, 0x7F, 0x03, 0x01, lsb, msb, 0xF7];
        let (destination, Notation::BarNumber(bar)) = message(&bytes) else {
            panic!()
        };
        assert_eq!(destination, Recipient::AllCall);
        assert_eq!(framed(destination, Notation::BarNumber(bar)), bytes);
        bar
    };
    assert_eq!(bar(0x00, 0x40), BarNumber::NotRunning);
    // `01 40` is the first number above the "not running" one: 8191 bars before the last.
    assert_eq!(
        bar(0x01, 0x40),
        BarNumber::CountIn(CountInBar::new(8191).unwrap())
    );
    assert_eq!(
        bar(0x7F, 0x7F),
        BarNumber::CountIn(CountInBar::new(1).unwrap())
    );
    assert_eq!(
        bar(0x00, 0x00),
        BarNumber::CountIn(CountInBar::new(0).unwrap())
    );
    assert_eq!(bar(0x01, 0x00), BarNumber::Song(SongBar::new(1).unwrap()));
    assert_eq!(
        bar(0x7E, 0x3F),
        BarNumber::Song(SongBar::new(8190).unwrap())
    );
    assert_eq!(bar(0x7F, 0x3F), BarNumber::Unknown);
    // The raw field of each is the one the table gives.
    assert_eq!(BarNumber::NotRunning.raw(), U14::new(0x2000).unwrap());
    assert_eq!(BarNumber::Unknown.raw(), U14::new(0x1FFF).unwrap());
    assert!(CountInBar::new(8192).is_none());
    assert!(SongBar::new(0).is_none());
    assert!(SongBar::new(8191).is_none());
    // Every 14-bit field is a bar number, and writes back as itself.
    for raw in 0..0x4000u16 {
        let raw = U14::new(raw).unwrap();
        assert_eq!(BarNumber::from(raw).raw(), raw);
    }
}

fn signature(
    timing: SignatureTiming,
    meter: MeterPair,
    clocks: u8,
    thirty_seconds: u8,
) -> NotationTimeSignature {
    NotationTimeSignature::new(timing, meter, u7(clocks), u7(thirty_seconds))
}

/// M1 p.54: `F0 7F <device id> 03 02 ln nn dd cc bb F7` (immediate) and `03 42` (delayed), `ln`
/// the number of data bytes to follow: 4. 6/8 is `nn = 6`, `dd = 3` (2^-3), a click every dotted
/// quarter (36 clocks) and 8 32nd notes in a quarter note.
#[test]
fn a_time_signature_is_immediate_or_delayed_by_bit_6_of_the_sub_id() {
    for (sub, timing) in [
        (0x02, SignatureTiming::Immediate),
        (0x42, SignatureTiming::Delayed),
    ] {
        let bytes = [
            0xF0, 0x7F, 0x7F, 0x03, sub, 0x04, 0x06, 0x03, 0x24, 0x08, 0xF7,
        ];
        let (destination, heard) = message(&bytes);
        assert_eq!(
            heard,
            Notation::TimeSignature(signature(timing, pair(6, 3), 36, 8))
        );
        assert_eq!(framed(destination, heard), bytes);
    }
}

/// M1 p.55: "the additional data must always be in pairs ... ln = 4 if there are no additional
/// time signatures. It is incremented by multiples of 2": a bar of 3/4 and 2/8 is `ln = 6`.
#[test]
fn a_compound_signature_adds_pairs_and_lengthens_ln_by_two_each() {
    let bytes = [
        0xF0, 0x7F, 0x01, 0x03, 0x42, 0x06, 0x03, 0x02, 0x18, 0x08, 0x02, 0x03, 0xF7,
    ];
    let (destination, heard) = message(&bytes);
    let expected = signature(SignatureTiming::Delayed, pair(3, 2), 24, 8)
        .with_pair(pair(2, 3))
        .unwrap();
    assert_eq!(heard, Notation::TimeSignature(expected));
    let Notation::TimeSignature(read) = heard else {
        panic!()
    };
    assert_eq!(read.additional(), [pair(2, 3)]);
    assert_eq!(framed(destination, heard), bytes);
    // The most `ln` a data byte holds is 126: 61 further pairs.
    let mut longest = signature(SignatureTiming::Immediate, pair(4, 2), 24, 8);
    for _ in 0..MAX_ADDITIONAL_PAIRS {
        longest = longest.with_pair(pair(1, 2)).unwrap();
    }
    assert!(longest.with_pair(pair(1, 2)).is_none());
    let bytes = framed(Recipient::AllCall, Notation::TimeSignature(longest));
    assert_eq!(bytes[5], 126);
    assert_eq!(message(&bytes).1, Notation::TimeSignature(longest));
}

/// M1 p.55: `ln` is 4 plus pairs and counts the bytes that follow it; any other length is
/// malformed, and a sub-ID#2 the table does not list is not read.
#[test]
fn a_time_signature_whose_length_disagrees_is_malformed() {
    for bytes in [
        // `ln` odd, below 4, short of its bytes, past its bytes.
        &[
            0xF0, 0x7F, 0x7F, 0x03, 0x02, 0x05, 0x06, 0x03, 0x24, 0x08, 0x01, 0xF7,
        ][..],
        &[0xF0, 0x7F, 0x7F, 0x03, 0x02, 0x02, 0x06, 0x03, 0xF7],
        &[
            0xF0, 0x7F, 0x7F, 0x03, 0x02, 0x06, 0x06, 0x03, 0x24, 0x08, 0xF7,
        ],
        &[
            0xF0, 0x7F, 0x7F, 0x03, 0x02, 0x04, 0x06, 0x03, 0x24, 0x08, 0x02, 0x03, 0xF7,
        ],
        &[0xF0, 0x7F, 0x7F, 0x03, 0x01, 0x00, 0xF7],
        &[0xF0, 0x7F, 0x7F, 0x03, 0x01, 0x00, 0x40, 0x00, 0xF7],
        &[0xF0, 0x7F, 0x7F, 0x03, 0xF7],
    ] {
        assert_eq!(parse(bytes), UniversalRead::Malformed, "{bytes:02X?}");
    }
    for bytes in [
        &[0xF0, 0x7F, 0x7F, 0x03, 0x03, 0x00, 0xF7][..],
        &[
            0xF0, 0x7F, 0x7F, 0x03, 0x22, 0x04, 0x06, 0x03, 0x24, 0x08, 0xF7,
        ],
    ] {
        assert_eq!(parse(bytes), UniversalRead::Unrecognized, "{bytes:02X?}");
    }
}

/// A pair converts to [`TimeSignature`] where it has one: the numerator 1 to 64 over the exponent
/// 0 to 6 (the wire allows more), and the other way always.
#[test]
fn a_pair_is_a_time_signature_where_the_range_allows() {
    assert_eq!(
        TimeSignature::try_from(pair(6, 3)),
        Ok(TimeSignature::from_numbers(6, 8).unwrap())
    );
    assert_eq!(
        TimeSignature::try_from(pair(4, 0)),
        Ok(TimeSignature::from_numbers(4, 1).unwrap())
    );
    assert_eq!(
        TimeSignature::try_from(pair(64, 6)),
        Ok(TimeSignature::from_numbers(64, 64).unwrap())
    );
    for refused in [pair(0, 2), pair(65, 2), pair(4, 7), pair(4, 127)] {
        assert_eq!(TimeSignature::try_from(refused), Err(refused));
    }
    let seven_eight = TimeSignature::from_numbers(7, 8).unwrap();
    assert_eq!(MeterPair::from(seven_eight), pair(7, 3));
    assert_eq!(
        TimeSignature::try_from(MeterPair::from(seven_eight)),
        Ok(seven_eight)
    );
}

mod properties {
    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed};

    fn message() -> impl Strategy<Value = Notation> {
        let pair = || (0u8..128, 0u8..128).prop_map(|(n, d)| super::pair(n, d));
        prop_oneof![
            (0u16..0x4000)
                .prop_map(|raw| Notation::BarNumber(BarNumber::from(U14::new(raw).unwrap()))),
            (
                prop::sample::select(vec![SignatureTiming::Immediate, SignatureTiming::Delayed]),
                pair(),
                (0u8..128, 0u8..128),
                proptest::collection::vec(pair(), 0..=MAX_ADDITIONAL_PAIRS),
            )
                .prop_map(|(timing, meter, (clocks, thirty_seconds), more)| {
                    let base = signature(timing, meter, clocks, thirty_seconds);
                    Notation::TimeSignature(
                        more.into_iter()
                            .fold(base, |sig, p| sig.with_pair(p).unwrap()),
                    )
                }),
        ]
    }

    proptest! {
        #![proptest_config(Config {
            cases: 512,
            failure_persistence: None,
            rng_seed: RngSeed::Fixed(0x4e4f_5400_0001),
            ..Config::default()
        })]

        /// What is written reads back as the same message, to every kind of recipient.
        #[test]
        fn a_written_message_reads_back(message in message(), device in 0u8..128) {
            let destination = Recipient::from(u7(device));
            prop_assert_eq!(parse(&framed(destination, message)), UniversalRead::Universal(Addressed {
                destination,
                message: Universal::Notation(message),
            }));
        }
    }
}
