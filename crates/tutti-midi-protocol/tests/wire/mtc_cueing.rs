//! MTC Cueing (the MIDI Time Code specification, MIDI Cueing): the Non-Real Time Set-Up
//! messages `F0 7E <device ID> 04 <type> hr mn sc fr ff sl sm <info> F7` and the Real Time
//! messages `F0 7F <device ID> 05 <type> sl sm <info> F7`.

use tutti_midi_protocol::machine_control::MmcSubframes;
use tutti_midi_protocol::mtc_cueing::{
    CueInfo, MTC_MAX_INFO_NIBBLES, MtcCueTime, MtcCueing, MtcEvent, MtcSetUp, MtcSetUpAction,
    MtcSpecial,
};
use tutti_midi_protocol::{
    Addressed, MtcRate, MtcTimeCode, Recipient, Universal, UniversalRead, read,
};
use tutti_ump::sysex::Sysex7Message;
use tutti_ump::{U4, U7, U14};

fn parse(bytes: &[u8]) -> UniversalRead {
    read(Sysex7Message::try_from(bytes).expect("a framed message"))
}

fn framed(message: Universal) -> Vec<u8> {
    let payload = Addressed {
        destination: Recipient::AllCall,
        message,
    }
    .payload();
    let mut bytes = vec![0xF0];
    bytes.extend(payload.iter().map(|b| b.get()));
    bytes.push(0xF7);
    bytes
}

fn universal(bytes: &[u8]) -> Universal {
    match parse(bytes) {
        UniversalRead::Universal(Addressed { message, .. }) => message,
        other => panic!("{other:02X?}"),
    }
}

fn set_up(bytes: &[u8]) -> MtcSetUp {
    match universal(bytes) {
        Universal::MtcSetUp(set_up) => set_up,
        other => panic!("{other:?}"),
    }
}

fn cueing(bytes: &[u8]) -> MtcCueing {
    match universal(bytes) {
        Universal::MtcCueing(cueing) => cueing,
        other => panic!("{other:?}"),
    }
}

fn u14(raw: u16) -> U14 {
    U14::new(raw).unwrap()
}

/// 10:59:30:24.99 at 25 frames: `hr` is `0yyzzzzz` with `yy` 01.
fn time() -> MtcCueTime {
    MtcCueTime {
        time_code: MtcTimeCode::new(MtcRate::Fps25, 10, 59, 30, 24).unwrap(),
        subframes: MmcSubframes::new(99).unwrap(),
    }
}

const TIME: [u8; 5] = [0x2A, 0x3B, 0x1E, 0x18, 0x63];

fn set_up_bytes(sub: u8, tail: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0xF0, 0x7E, 0x7F, 0x04, sub];
    bytes.extend_from_slice(&TIME);
    bytes.extend_from_slice(tail);
    bytes.push(0xF7);
    bytes
}

/// The MIDI Cueing table: set-up types `00` to `0E`, the event number `sl sm` LSB first. The
/// event number of a punch is its track; here 300 is `2C 02`.
#[test]
fn every_set_up_type_is_read_and_written() {
    let n = u14(300);
    let note_on = CueInfo::from_data(&[0x91, 0x46, 0x7F]).unwrap();
    let info_tail = [0x2C, 0x02, 0x01, 0x09, 0x06, 0x04, 0x0F, 0x07];
    let cases: Vec<(u8, Vec<u8>, MtcSetUpAction)> = vec![
        (
            0x01,
            vec![0x2C, 0x02],
            MtcSetUpAction::Event(MtcEvent::PunchIn(n)),
        ),
        (
            0x02,
            vec![0x2C, 0x02],
            MtcSetUpAction::Event(MtcEvent::PunchOut(n)),
        ),
        (0x03, vec![0x2C, 0x02], MtcSetUpAction::DeletePunchIn(n)),
        (0x04, vec![0x2C, 0x02], MtcSetUpAction::DeletePunchOut(n)),
        (
            0x05,
            vec![0x2C, 0x02],
            MtcSetUpAction::Event(MtcEvent::EventStart(n)),
        ),
        (
            0x06,
            vec![0x2C, 0x02],
            MtcSetUpAction::Event(MtcEvent::EventStop(n)),
        ),
        (
            0x07,
            info_tail.to_vec(),
            MtcSetUpAction::Event(MtcEvent::EventStartWithInfo(n, note_on)),
        ),
        (
            0x08,
            info_tail.to_vec(),
            MtcSetUpAction::Event(MtcEvent::EventStopWithInfo(n, note_on)),
        ),
        (0x09, vec![0x2C, 0x02], MtcSetUpAction::DeleteEventStart(n)),
        (0x0A, vec![0x2C, 0x02], MtcSetUpAction::DeleteEventStop(n)),
        (
            0x0B,
            vec![0x2C, 0x02],
            MtcSetUpAction::Event(MtcEvent::CuePoint(n)),
        ),
        (
            0x0C,
            info_tail.to_vec(),
            MtcSetUpAction::Event(MtcEvent::CuePointWithInfo(n, note_on)),
        ),
        (0x0D, vec![0x2C, 0x02], MtcSetUpAction::DeleteCuePoint(n)),
        (
            0x0E,
            vec![0x2C, 0x02],
            MtcSetUpAction::Event(MtcEvent::EventName(n, CueInfo::empty())),
        ),
    ];
    for (sub, tail, action) in cases {
        let bytes = set_up_bytes(sub, &tail);
        let expected = MtcSetUp {
            time: time(),
            action,
        };
        assert_eq!(set_up(&bytes), expected, "{sub:02X}");
        assert_eq!(
            framed(Universal::MtcSetUp(expected)),
            bytes.as_slice(),
            "{sub:02X}"
        );
    }
}

/// The MIDI Cueing text: additional information is nibblized, least significant nibble first;
/// "a MIDI Note On message such as 91 46 7F would be nibblized and sent as 01 09 06 04 0F 07", and
/// an Event Name is nibblized ASCII.
#[test]
fn additional_information_is_nibblized_least_significant_nibble_first() {
    let info = CueInfo::from_data(&[0x91, 0x46, 0x7F]).unwrap();
    let nibbles: Vec<u8> = info.nibbles().iter().map(|n| n.get()).collect();
    assert_eq!(nibbles, [0x01, 0x09, 0x06, 0x04, 0x0F, 0x07]);
    assert_eq!(info.data().collect::<Vec<_>>(), [0x91, 0x46, 0x7F]);
    // "Hit" is 48 69 74.
    let name = CueInfo::from_data(b"Hit").unwrap();
    let bytes = set_up_bytes(0x0E, &[0x00, 0x00, 0x08, 0x04, 0x09, 0x06, 0x04, 0x07]);
    assert_eq!(
        set_up(&bytes).action,
        MtcSetUpAction::Event(MtcEvent::EventName(u14(0), name))
    );
    assert_eq!(name.data().collect::<Vec<_>>(), b"Hit");
    // An odd number of nibbles is kept, its last nibble has no byte.
    let odd = CueInfo::from_nibbles(&[
        U4::new(1).unwrap(),
        U4::new(2).unwrap(),
        U4::new(3).unwrap(),
    ])
    .unwrap();
    assert_eq!(odd.data().collect::<Vec<_>>(), [0x21]);
    // Bounded: 128 nibbles.
    assert!(CueInfo::from_nibbles(&[U4::new(0).unwrap(); MTC_MAX_INFO_NIBBLES]).is_some());
    assert!(CueInfo::from_nibbles(&[U4::new(0).unwrap(); MTC_MAX_INFO_NIBBLES + 1]).is_none());
    let mut over = vec![0x00, 0x00];
    over.extend([0x01; MTC_MAX_INFO_NIBBLES + 1]);
    assert_eq!(parse(&set_up_bytes(0x07, &over)), UniversalRead::Malformed);
    // A byte over 0F is no nibble.
    assert_eq!(
        parse(&set_up_bytes(0x07, &[0, 0, 0x10])),
        UniversalRead::Malformed
    );
    // Types without information end after the number.
    assert_eq!(
        parse(&set_up_bytes(0x05, &[0, 0, 0x01])),
        UniversalRead::Malformed
    );
}

/// The MIDI Cueing text: Special takes the place of the event number with `00 00` Time Code
/// Offset, `01 00` Enable Event List, `02 00` Disable, `03 00` Clear, `04 00` System Stop and
/// `05 00` Event List Request; others are reserved.
#[test]
fn the_special_set_ups_are_six_and_the_rest_reserved() {
    for (code, special) in [
        (0, MtcSpecial::TimeCodeOffset),
        (1, MtcSpecial::EnableEventList),
        (2, MtcSpecial::DisableEventList),
        (3, MtcSpecial::ClearEventList),
        (4, MtcSpecial::SystemStop),
        (5, MtcSpecial::EventListRequest),
    ] {
        let bytes = set_up_bytes(0x00, &[code, 0x00]);
        let expected = MtcSetUp {
            time: time(),
            action: MtcSetUpAction::Special(special),
        };
        assert_eq!(set_up(&bytes), expected);
        assert_eq!(framed(Universal::MtcSetUp(expected)), bytes);
    }
    for reserved in [[0x06, 0x00], [0x00, 0x01], [0x7F, 0x7F]] {
        assert_eq!(
            parse(&set_up_bytes(0x00, &reserved)),
            UniversalRead::Unrecognized,
            "{reserved:02X?}"
        );
    }
    // A Special cut before its `sl sm` is malformed.
    assert_eq!(parse(&set_up_bytes(0x00, &[])), UniversalRead::Malformed);
}

/// The time is `hr mn sc fr ff` with `hr` as `0yyzzzzz` (00 24, 01 25, 10 30 drop, 11 30 frames),
/// the fractional frame 00 to 99, and a frame below the rate's labels a second.
#[test]
fn the_set_up_time_is_a_time_code_with_hundredths_of_a_frame() {
    for (code, rate) in [
        (0u8, MtcRate::Fps24),
        (1, MtcRate::Fps25),
        (2, MtcRate::Fps2997Df),
        (3, MtcRate::Fps30),
    ] {
        let mut bytes = set_up_bytes(0x01, &[0, 0]);
        bytes[5] = code << 5 | 23;
        bytes[8] = 0x17;
        assert_eq!(set_up(&bytes).time.time_code.rate(), rate);
        assert_eq!(set_up(&bytes).time.time_code.timecode().hours(), 23);
    }
    let mut bytes = set_up_bytes(0x01, &[0, 0]);
    bytes[9] = 100;
    assert_eq!(parse(&bytes), UniversalRead::Malformed);
    let mut bytes = set_up_bytes(0x01, &[0, 0]);
    bytes[8] = 25;
    assert_eq!(parse(&bytes), UniversalRead::Malformed);
    assert_eq!(
        parse(&[0xF0, 0x7E, 0x7F, 0x04, 0x01, 0x2A, 0x3B, 0xF7]),
        UniversalRead::Malformed
    );
    // A set-up type above 0E is not read.
    assert_eq!(
        parse(&set_up_bytes(0x0F, &[0, 0])),
        UniversalRead::Unrecognized
    );
}

/// The Real Time table: `00` Special (only `04 00`, System Stop), `01 02 05 06 07 08 0B 0C 0E`;
/// `03 04 09 0A 0D` are reserved. The message has no time.
#[test]
fn the_real_time_messages_have_no_time_and_no_deletes() {
    let n = u14(300);
    let info = CueInfo::from_data(&[0x91, 0x46, 0x7F]).unwrap();
    let info_tail = [0x2C, 0x02, 0x01, 0x09, 0x06, 0x04, 0x0F, 0x07];
    let cases: Vec<(u8, Vec<u8>, MtcCueing)> = vec![
        (0x00, vec![0x04, 0x00], MtcCueing::SystemStop),
        (
            0x01,
            vec![0x2C, 0x02],
            MtcCueing::Event(MtcEvent::PunchIn(n)),
        ),
        (
            0x02,
            vec![0x2C, 0x02],
            MtcCueing::Event(MtcEvent::PunchOut(n)),
        ),
        (
            0x05,
            vec![0x2C, 0x02],
            MtcCueing::Event(MtcEvent::EventStart(n)),
        ),
        (
            0x06,
            vec![0x2C, 0x02],
            MtcCueing::Event(MtcEvent::EventStop(n)),
        ),
        (
            0x07,
            info_tail.to_vec(),
            MtcCueing::Event(MtcEvent::EventStartWithInfo(n, info)),
        ),
        (
            0x08,
            info_tail.to_vec(),
            MtcCueing::Event(MtcEvent::EventStopWithInfo(n, info)),
        ),
        (
            0x0B,
            vec![0x2C, 0x02],
            MtcCueing::Event(MtcEvent::CuePoint(n)),
        ),
        (
            0x0C,
            info_tail.to_vec(),
            MtcCueing::Event(MtcEvent::CuePointWithInfo(n, info)),
        ),
        (
            0x0E,
            info_tail.to_vec(),
            MtcCueing::Event(MtcEvent::EventName(n, info)),
        ),
    ];
    for (sub, tail, expected) in cases {
        let mut bytes = vec![0xF0, 0x7F, 0x7F, 0x05, sub];
        bytes.extend_from_slice(&tail);
        bytes.push(0xF7);
        assert_eq!(cueing(&bytes), expected, "{sub:02X}");
        assert_eq!(framed(Universal::MtcCueing(expected)), bytes, "{sub:02X}");
    }
    for reserved in [0x03, 0x04, 0x09, 0x0A, 0x0D, 0x0F] {
        assert_eq!(
            parse(&[0xF0, 0x7F, 0x7F, 0x05, reserved, 0x00, 0x00, 0xF7]),
            UniversalRead::Unrecognized,
            "{reserved:02X}"
        );
    }
    // "Event Number = 04 00 = System Stop (all others reserved)".
    for special in [[0x00, 0x00], [0x01, 0x00], [0x04, 0x01]] {
        assert_eq!(
            parse(&[0xF0, 0x7F, 0x7F, 0x05, 0x00, special[0], special[1], 0xF7]),
            UniversalRead::Unrecognized
        );
    }
    assert_eq!(
        parse(&[0xF0, 0x7F, 0x7F, 0x05, 0x05, 0x00, 0xF7]),
        UniversalRead::Malformed
    );
}

mod properties {
    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed};

    fn number() -> impl Strategy<Value = U14> {
        (0u16..0x4000).prop_map(u14)
    }

    fn info() -> impl Strategy<Value = CueInfo> {
        proptest::collection::vec(0u8..16, 0..=MTC_MAX_INFO_NIBBLES).prop_map(|nibbles| {
            let nibbles: Vec<U4> = nibbles.into_iter().map(|n| U4::new(n).unwrap()).collect();
            CueInfo::from_nibbles(&nibbles).unwrap()
        })
    }

    fn event() -> impl Strategy<Value = MtcEvent> {
        prop_oneof![
            number().prop_map(MtcEvent::PunchIn),
            number().prop_map(MtcEvent::PunchOut),
            number().prop_map(MtcEvent::EventStart),
            number().prop_map(MtcEvent::EventStop),
            (number(), info()).prop_map(|(n, i)| MtcEvent::EventStartWithInfo(n, i)),
            (number(), info()).prop_map(|(n, i)| MtcEvent::EventStopWithInfo(n, i)),
            number().prop_map(MtcEvent::CuePoint),
            (number(), info()).prop_map(|(n, i)| MtcEvent::CuePointWithInfo(n, i)),
            (number(), info()).prop_map(|(n, i)| MtcEvent::EventName(n, i)),
        ]
    }

    fn cue_time() -> impl Strategy<Value = MtcCueTime> {
        (
            prop::sample::select(MtcRate::ALL.to_vec()),
            0u8..24,
            0u8..60,
            0u8..60,
            0u8..24,
            0u8..100,
        )
            .prop_map(|(rate, h, m, s, f, ff)| MtcCueTime {
                time_code: MtcTimeCode::new(rate, h, m, s, f).unwrap(),
                subframes: MmcSubframes::new(ff).unwrap(),
            })
    }

    fn action() -> impl Strategy<Value = MtcSetUpAction> {
        prop_oneof![
            prop::sample::select(vec![
                MtcSpecial::TimeCodeOffset,
                MtcSpecial::EnableEventList,
                MtcSpecial::DisableEventList,
                MtcSpecial::ClearEventList,
                MtcSpecial::SystemStop,
                MtcSpecial::EventListRequest,
            ])
            .prop_map(MtcSetUpAction::Special),
            event().prop_map(MtcSetUpAction::Event),
            number().prop_map(MtcSetUpAction::DeletePunchIn),
            number().prop_map(MtcSetUpAction::DeletePunchOut),
            number().prop_map(MtcSetUpAction::DeleteEventStart),
            number().prop_map(MtcSetUpAction::DeleteEventStop),
            number().prop_map(MtcSetUpAction::DeleteCuePoint),
        ]
    }

    proptest! {
        #![proptest_config(Config {
            cases: 512,
            failure_persistence: None,
            rng_seed: RngSeed::Fixed(0x4d54_4300_0001),
            ..Config::default()
        })]

        /// What is written reads back as the same message, to every kind of recipient.
        #[test]
        fn a_written_set_up_reads_back(time in cue_time(), action in action(), device in 0u8..128) {
            let destination = Recipient::from(U7::new(device).unwrap());
            let message = Universal::MtcSetUp(MtcSetUp { time, action });
            let payload = Addressed { destination, message }.payload();
            let mut bytes = vec![0xF0];
            bytes.extend(payload.iter().map(|b| b.get()));
            bytes.push(0xF7);
            prop_assert_eq!(parse(&bytes), UniversalRead::Universal(Addressed { destination, message }));
        }

        /// The same of the Real Time form.
        #[test]
        fn a_written_cueing_message_reads_back(event in event(), stop in any::<bool>(), device in 0u8..128) {
            let destination = Recipient::from(U7::new(device).unwrap());
            let message = Universal::MtcCueing(if stop { MtcCueing::SystemStop } else { MtcCueing::Event(event) });
            let payload = Addressed { destination, message }.payload();
            let mut bytes = vec![0xF0];
            bytes.extend(payload.iter().map(|b| b.get()));
            bytes.push(0xF7);
            prop_assert_eq!(parse(&bytes), UniversalRead::Universal(Addressed { destination, message }));
        }
    }
}
