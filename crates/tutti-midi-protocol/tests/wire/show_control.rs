//! MIDI Show Control (MSC 1.1.1): the message `F0 7F <device_ID> 02 <command_format> <command>
//! <data> F7`, its cue and time data, and the two-phase commit messages.

use tutti_midi_protocol::machine_control::{
    MmcCodeStatus, MmcSign, MmcSubframes, MmcTimeCode, MmcTimeLabel, MmcTimeTail,
};
use tutti_midi_protocol::show_control::{
    SHOW_CUE_MAX_BYTES, ShowChecksum, ShowCommand, ShowCommandFormat, ShowControl,
    ShowControlError, ShowCue, ShowCueError, ShowCueField, ShowStatus, ShowTime,
};
use tutti_midi_protocol::{
    Addressed, BadChecksum, Checksum, MtcRate, MtcTimeCode, Recipient, SysexDeviceId, Universal,
    UniversalRead, read,
};
use tutti_ump::sysex::Sysex7Message;
use tutti_ump::{U7, U14};

fn parse(bytes: &[u8]) -> UniversalRead {
    read(Sysex7Message::try_from(bytes).expect("a framed message"))
}

fn message(bytes: &[u8]) -> (Recipient, ShowControl) {
    match parse(bytes) {
        UniversalRead::Universal(Addressed {
            destination,
            message: Universal::ShowControl(message),
        }) => (destination, message),
        other => panic!("{other:02X?}"),
    }
}

/// The payload bytes of a message to `destination`, framed with `F0` and `F7`.
fn framed(destination: Recipient, message: ShowControl) -> Vec<u8> {
    let payload = Addressed {
        destination,
        message: Universal::ShowControl(message),
    }
    .payload();
    let mut bytes = vec![0xF0];
    bytes.extend(payload.iter().map(|b| b.get()));
    bytes.push(0xF7);
    bytes
}

fn cue(number: &str) -> ShowCue {
    ShowCue::new(number).unwrap()
}

fn u14(raw: u16) -> U14 {
    U14::new(raw).unwrap()
}

fn u7s<const N: usize>(bytes: [u8; N]) -> [U7; N] {
    bytes.map(|byte| U7::new(byte).unwrap())
}

/// 01:02:03:04.50 at 30 frames: `hr` is `0tthhhhh` with `tt` 11 (MSC section 3.2.1).
fn time() -> ShowTime {
    let label = MmcTimeLabel::new(MtcTimeCode::new(MtcRate::Fps30, 1, 2, 3, 4).unwrap());
    ShowTime::new(MmcTimeCode {
        label,
        tail: MmcTimeTail::Subframes(MmcSubframes::new(50).unwrap()),
    })
    .unwrap()
}

const TIME_BYTES: [u8; 5] = [0x61, 0x02, 0x03, 0x04, 0x32];

/// MSC section 3.1: cue 235.6 in list 36.6 on path 59 is the hex data
/// `32 33 35 2E 36 00 33 36 2E 36 00 35 39`.
#[test]
fn a_cue_is_number_list_and_path_as_ascii_with_null_delimiters() {
    let bytes = [
        0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x01, 0x32, 0x33, 0x35, 0x2E, 0x36, 0x00, 0x33, 0x36, 0x2E,
        0x36, 0x00, 0x35, 0x39, 0xF7,
    ];
    let (destination, heard) = message(&bytes);
    assert_eq!(destination, Recipient::AllCall);
    assert_eq!(heard.format(), ShowCommandFormat::Lighting);
    let expected = cue("235.6")
        .with_list("36.6")
        .unwrap()
        .with_path("59")
        .unwrap();
    assert_eq!(heard.command(), ShowCommand::Go(Some(expected)));
    assert_eq!(framed(destination, heard), bytes);
    // `<Q_number> F7` and `<Q_number> 00 <Q_list> F7` are the two short forms.
    let (_, number_only) = message(&[0xF0, 0x7F, 0x01, 0x02, 0x01, 0x01, 0x31, 0x32, 0xF7]);
    assert_eq!(number_only.command(), ShowCommand::Go(Some(cue("12"))));
    let (_, with_list) = message(&[0xF0, 0x7F, 0x01, 0x02, 0x01, 0x01, 0x31, 0x00, 0x32, 0xF7]);
    assert_eq!(
        with_list.command(),
        ShowCommand::Go(Some(cue("1").with_list("2").unwrap()))
    );
}

/// MSC section 3.1: a receiver accepts more than one delimiter, also directly before `F7` and
/// when no cue is sent: GO, STOP and RESUME take an optional cue (section 5).
#[test]
fn extra_delimiters_and_no_cue_are_accepted() {
    for tail in [&[][..], &[0x00], &[0x00, 0x00, 0x00]] {
        let mut bytes = vec![0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x02];
        bytes.extend_from_slice(tail);
        bytes.push(0xF7);
        assert_eq!(
            message(&bytes).1.command(),
            ShowCommand::Stop(None),
            "{tail:?}"
        );
    }
    let (_, trailing) = message(&[0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x03, 0x37, 0x00, 0x00, 0xF7]);
    assert_eq!(trailing.command(), ShowCommand::Resume(Some(cue("7"))));
    // Two decimal points together are accepted (section 3.1).
    let (_, dots) = message(&[
        0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x01, 0x31, 0x2E, 0x2E, 0x32, 0xF7,
    ]);
    assert_eq!(dots.command(), ShowCommand::Go(Some(cue("1..2"))));
}

/// MSC section 3.1: the number is required when the list is sent, and the list when the path is;
/// the fields are ASCII digits and decimal points.
#[test]
fn a_cue_that_breaks_the_field_rules_is_malformed() {
    for bytes in [
        // A list without a number.
        &[0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x01, 0x00, 0x31, 0xF7][..],
        // A path without a list.
        &[
            0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x01, 0x31, 0x00, 0x00, 0x32, 0xF7,
        ],
        // A letter in a number.
        &[0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x01, 0x31, 0x41, 0xF7],
        // A fourth field.
        &[
            0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x01, 0x31, 0x00, 0x32, 0x00, 0x33, 0x00, 0x34, 0xF7,
        ],
        // LOAD requires its number.
        &[0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x05, 0xF7],
    ] {
        assert_eq!(parse(bytes), UniversalRead::Malformed, "{bytes:02X?}");
    }
    assert_eq!(ShowCue::new(""), Err(ShowCueError::Empty));
    assert_eq!(ShowCue::new("1a"), Err(ShowCueError::NotNumber));
    assert_eq!(
        ShowCue::new("1").unwrap().with_path("2"),
        Err(ShowCueError::PathWithoutList)
    );
    assert_eq!(ShowCueField::new("-1"), Err(ShowCueError::NotNumber));
}

/// MSC section 4.1: the command_format codes of the index list.
#[test]
fn the_command_formats_are_the_index_list() {
    use ShowCommandFormat::*;
    let list = [
        (0x01, Lighting),
        (0x02, MovingLights),
        (0x03, ColorChangers),
        (0x04, Strobes),
        (0x05, Lasers),
        (0x06, Chasers),
        (0x10, Sound),
        (0x11, Music),
        (0x12, CdPlayers),
        (0x13, EpromPlayback),
        (0x14, AudioTapeMachines),
        (0x15, Intercoms),
        (0x16, Amplifiers),
        (0x17, AudioEffectsDevices),
        (0x18, Equalizers),
        (0x20, Machinery),
        (0x21, Rigging),
        (0x22, Flys),
        (0x23, Lifts),
        (0x24, Turntables),
        (0x25, Trusses),
        (0x26, Robots),
        (0x27, Animation),
        (0x28, Floats),
        (0x29, Breakaways),
        (0x2A, Barges),
        (0x30, Video),
        (0x31, VideoTapeMachines),
        (0x32, VideoCassetteMachines),
        (0x33, VideoDiscPlayers),
        (0x34, VideoSwitchers),
        (0x35, VideoEffects),
        (0x36, VideoCharacterGenerators),
        (0x37, VideoStillStores),
        (0x38, VideoMonitors),
        (0x40, Projection),
        (0x41, FilmProjectors),
        (0x42, SlideProjectors),
        (0x43, VideoProjectors),
        (0x44, Dissolvers),
        (0x45, ShutterControls),
        (0x50, ProcessControl),
        (0x51, HydraulicOil),
        (0x52, Water),
        (0x53, CarbonDioxide),
        (0x54, CompressedAir),
        (0x55, NaturalGas),
        (0x56, Fog),
        (0x57, Smoke),
        (0x58, CrackedHaze),
        (0x60, Pyro),
        (0x61, Fireworks),
        (0x62, Explosions),
        (0x63, Flame),
        (0x64, SmokePots),
        (0x7F, AllTypes),
    ];
    for (code, format) in list {
        let (_, heard) = message(&[0xF0, 0x7F, 0x7F, 0x02, code, 0x08, 0xF7]);
        assert_eq!(
            (heard.format(), heard.command()),
            (format, ShowCommand::AllOff),
            "{code:02X}"
        );
        assert_eq!(format.wire(), code);
    }
}

/// MSC sections 2.3 to 2.5: `command_format 00` and `command 00` are reserved for extensions,
/// and the codes the index lists leave out mean nothing: a receiver ignores them.
#[test]
fn reserved_and_undefined_codes_are_unrecognized() {
    for bytes in [
        &[0xF0, 0x7F, 0x7F, 0x02, 0x00, 0x01, 0xF7][..],
        &[0xF0, 0x7F, 0x7F, 0x02, 0x09, 0x01, 0xF7],
        &[0xF0, 0x7F, 0x7F, 0x02, 0x70, 0x01, 0xF7],
        &[0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x00, 0xF7],
        &[0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x0C, 0xF7],
        &[0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x1F, 0xF7],
        &[0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x27, 0xF7],
        &[0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x7F, 0xF7],
    ] {
        assert_eq!(parse(bytes), UniversalRead::Unrecognized, "{bytes:02X?}");
    }
    // A message cut inside its sub-ids is malformed, not of another kind.
    assert_eq!(
        parse(&[0xF0, 0x7F, 0x7F, 0x02, 0xF7]),
        UniversalRead::Malformed
    );
    assert_eq!(
        parse(&[0xF0, 0x7F, 0x7F, 0x02, 0x01, 0xF7]),
        UniversalRead::Malformed
    );
}

/// MSC section 2.2: a device id of `00` to `6F` is an individual, `70` to `7E` a group and `7F`
/// the all-call; with command_format All-types the all-call resets a whole system: `7F 7F 02 7F 0A`.
#[test]
fn the_all_types_reset_to_all_call_is_one_message() {
    let bytes = [0xF0, 0x7F, 0x7F, 0x02, 0x7F, 0x0A, 0xF7];
    let (destination, heard) = message(&bytes);
    assert_eq!(destination, Recipient::AllCall);
    assert_eq!(
        heard,
        ShowControl::new(ShowCommandFormat::AllTypes, ShowCommand::Reset).unwrap()
    );
    assert_eq!(framed(destination, heard), bytes);
    let (group, _) = message(&[0xF0, 0x7F, 0x70, 0x02, 0x01, 0x01, 0xF7]);
    assert_eq!(group, Recipient::Device(SysexDeviceId::new(0x70).unwrap()));
}

/// MSC section 5 and 4.3: the commands with no data, the clock commands' lists, FIRE's macro
/// number, and SET's 4 or 9 data bytes (a generic control and its value, each 14 bits LSB first,
/// and an optional time).
#[test]
fn the_general_and_sound_commands_carry_their_data() {
    let framed_message = |code: u8, data: &[u8]| {
        let mut bytes = vec![0xF0, 0x7F, 0x7F, 0x02, 0x01, code];
        bytes.extend_from_slice(data);
        bytes.push(0xF7);
        bytes
    };
    let field = |text: &str| ShowCueField::new(text).unwrap();
    let cases: Vec<(u8, Vec<u8>, ShowCommand)> = vec![
        (
            0x04,
            [&TIME_BYTES[..], &[0x35]].concat(),
            ShowCommand::TimedGo {
                time: time(),
                cue: Some(cue("5")),
            },
        ),
        (
            0x04,
            TIME_BYTES.to_vec(),
            ShowCommand::TimedGo {
                time: time(),
                cue: None,
            },
        ),
        (0x05, vec![0x31, 0x2E, 0x32], ShowCommand::Load(cue("1.2"))),
        (
            0x06,
            vec![0x00, 0x04, 0x7F, 0x01],
            ShowCommand::Set {
                control: u14(512),
                value: u14(255),
                time: None,
            },
        ),
        (
            0x06,
            [&[0x00, 0x04, 0x7F, 0x01][..], &TIME_BYTES].concat(),
            ShowCommand::Set {
                control: u14(512),
                value: u14(255),
                time: Some(time()),
            },
        ),
        (0x07, vec![0x05], ShowCommand::Fire(U7::new(5).unwrap())),
        (0x08, vec![], ShowCommand::AllOff),
        (0x09, vec![], ShowCommand::Restore),
        (0x0A, vec![], ShowCommand::Reset),
        (0x0B, vec![0x39], ShowCommand::GoOff(Some(cue("9")))),
        (0x10, vec![], ShowCommand::GoJamClock(None)),
        (0x11, vec![0x32], ShowCommand::StandbyPlus(Some(field("2")))),
        (0x12, vec![], ShowCommand::StandbyMinus(None)),
        (
            0x13,
            vec![0x33],
            ShowCommand::SequencePlus(Some(field("3"))),
        ),
        (0x14, vec![], ShowCommand::SequenceMinus(None)),
        (0x15, vec![], ShowCommand::StartClock(None)),
        (0x16, vec![0x31], ShowCommand::StopClock(Some(field("1")))),
        (0x17, vec![], ShowCommand::ZeroClock(None)),
        (
            0x18,
            TIME_BYTES.to_vec(),
            ShowCommand::SetClock {
                time: time(),
                list: None,
            },
        ),
        (
            0x18,
            [&TIME_BYTES[..], &[0x34]].concat(),
            ShowCommand::SetClock {
                time: time(),
                list: Some(field("4")),
            },
        ),
        (0x19, vec![], ShowCommand::MtcChaseOn(None)),
        (0x1A, vec![0x35], ShowCommand::MtcChaseOff(Some(field("5")))),
        (
            0x1B,
            vec![0x36, 0x2E, 0x36],
            ShowCommand::OpenCueList(field("6.6")),
        ),
        (0x1C, vec![0x37], ShowCommand::CloseCueList(field("7"))),
        (
            0x1D,
            vec![0x35, 0x39],
            ShowCommand::OpenCuePath(field("59")),
        ),
        (0x1E, vec![0x38], ShowCommand::CloseCuePath(field("8"))),
    ];
    for (code, data, command) in cases {
        let bytes = framed_message(code, &data);
        let (destination, heard) = message(&bytes);
        assert_eq!(heard.command(), command, "{code:02X}");
        assert_eq!(framed(destination, heard), bytes, "{code:02X}");
    }
    // OPEN_CUE_LIST requires its list (section 5).
    assert_eq!(parse(&framed_message(0x1B, &[])), UniversalRead::Malformed);
    // SET is 4 or 9 data bytes.
    assert_eq!(
        parse(&framed_message(0x06, &[0, 4, 0x7F, 1, 0x61])),
        UniversalRead::Malformed
    );
}

/// MSC section 3.2.1: `hr mn sc fr ff`: `hr` is `0tthhhhh` with `tt` 00 24, 01 25, 10 30 drop, 11
/// 30 frame, `mn` is `0cmmmmmm` with the colour frame bit, `sc` is `0kssssss` with `k` reserved
/// zero, `fr` is `0gifffff` with the sign and the final-byte bit, and `ff` is 0 to 99 hundredths
/// of a frame or, when `i` is set, the status `0evdxxxx` with the reserved nibble zero.
#[test]
fn the_standard_time_has_flags_subframes_and_status() {
    let data = |fr: u8, last: u8, mn: u8, sc: u8| {
        vec![
            0xF0,
            0x7F,
            0x7F,
            0x02,
            0x01,
            0x18,
            0x20 | 23,
            mn,
            sc,
            fr,
            last,
            0xF7,
        ]
    };
    let (_, subframes) = message(&data(0x14, 99, 0x40 | 59, 58));
    let ShowCommand::SetClock { time, .. } = subframes.command() else {
        panic!()
    };
    let code = time.time_code();
    assert_eq!(
        code.tail,
        MmcTimeTail::Subframes(MmcSubframes::new(99).unwrap())
    );
    assert!(code.label.color_frame());
    assert_eq!(
        code.label.time_code(),
        MtcTimeCode::new(MtcRate::Fps25, 23, 59, 58, 20).unwrap()
    );
    // Bit 5 of `fr` is `i`: the last byte is status. `evd` set: 0b0111_0000.
    let (_, status) = message(&data(0x20 | 0x40 | 1, 0x70, 0, 0));
    let ShowCommand::SetClock { time, .. } = status.command() else {
        panic!()
    };
    assert_eq!(time.time_code().label.sign(), MmcSign::Negative);
    assert_eq!(
        time.time_code().tail,
        MmcTimeTail::Status(MmcCodeStatus {
            estimated: true,
            invalid: true,
            field_one: true,
            no_time_code: false,
        })
    );
    for bad in [
        // `k`, reserved: a set bit 6 of the seconds byte (Machine Control's blank flag).
        data(0, 0, 0, 0x40),
        // 100 hundredths of a frame.
        data(0, 100, 0, 0),
        // The reserved nibble of the status, and Machine Control's "no time code" bit.
        data(0x20, 0x01, 0, 0),
        data(0x20, 0x08, 0, 0),
        // Frame 25 at 25 frames.
        data(25, 0, 0, 0),
    ] {
        assert_eq!(parse(&bad), UniversalRead::Malformed, "{bad:02X?}");
    }
}

/// MSC section 6.7: the status `(s1 * 4) + (s2 * 512)`, as the two bytes of the tables: `80 24`
/// (not standing by) is `09 40`.
#[test]
fn a_status_code_is_s1_times_four_plus_s2_times_512() {
    let cases = [
        (ShowStatus::UNKNOWN, 0x0000, [0x00, 0x00]),
        (ShowStatus::CHECKSUM_ERROR, 0x8000, [0x00, 0x40]),
        (ShowStatus::COMPLETING, 0x8004, [0x01, 0x40]),
        (ShowStatus::TIMEOUT, 0x8020, [0x08, 0x40]),
        (ShowStatus::NOT_STANDING_BY, 0x8024, [0x09, 0x40]),
        (
            ShowStatus::DEADMAN_INTERLOCK_NOT_ESTABLISHED,
            0x8040,
            [0x10, 0x40],
        ),
        (ShowStatus::TOO_MANY_CUES_ACTIVE, 0x805C, [0x17, 0x40]),
        (ShowStatus::READING_NEW_CUES, 0x80B0, [0x2C, 0x40]),
    ];
    for (status, code, bytes) in cases {
        assert_eq!(status.get(), code);
        assert_eq!(status.to_bytes().map(|b| b.get()), bytes);
        let [s1, s2] = u7s(bytes);
        assert_eq!(ShowStatus::from_bytes(s1, s2), status);
    }
    // A command_format dependent code: `10 04` is a data pair `01 08`.
    let [s1, s2] = u7s([0x01, 0x08]);
    assert_eq!(ShowStatus::from_bytes(s1, s2).get(), 0x1004);
    assert!(ShowStatus::new(0x8002).is_none());
    assert!(ShowStatus::new(0xFFFC).is_some());
}

/// MSC section 5, 20 to 26: the two-phase commit messages carry `cc cc` (the checksum, which the writer
/// computes and the reader verifies) and `nn nn` (the sequence number), 14 bits LSB first, and STANDBY and GO_2PC four cue data values; the
/// example of section 6.9.1 sends ABORT for sequence 7 with `80 40`.
#[test]
fn the_two_phase_commit_messages_carry_checksum_sequence_and_status() {
    // The first two data bytes are the checksum, set by `msc_checksum` below.
    let framed_message = |code: u8, data: &[u8]| {
        let mut bytes = vec![0xF0, 0x7F, 0x7F, 0x02, 0x24, code];
        bytes.extend_from_slice(data);
        bytes.push(0xF7);
        let sum = msc_checksum(0x7F, &bytes[4..bytes.len() - 1]);
        bytes[6..8].copy_from_slice(&sum);
        bytes
    };
    let sequence = u14(7);
    let cases: Vec<(u8, Vec<u8>, ShowCommand)> = vec![
        (
            0x20,
            vec![0x00, 0x00, 0x07, 0x00, 1, 2, 3, 4, 0x33, 0x34],
            ShowCommand::Standby {
                sequence,
                data: u7s([1, 2, 3, 4]),
                cue: cue("34"),
            },
        ),
        (
            0x21,
            [&[0x00, 0x00, 0x07, 0x00][..], &TIME_BYTES, &[0x33, 0x34]].concat(),
            ShowCommand::StandingBy {
                sequence,
                max_time: time(),
                cue: Some(cue("34")),
            },
        ),
        (
            0x21,
            [&[0x00, 0x00, 0x07, 0x00][..], &TIME_BYTES].concat(),
            ShowCommand::StandingBy {
                sequence,
                max_time: time(),
                cue: None,
            },
        ),
        (
            0x22,
            vec![0x00, 0x00, 0x07, 0x00, 0, 0, 0, 0, 0x33, 0x34, 0x2E, 0x31],
            ShowCommand::Go2pc {
                sequence,
                data: u7s([0; 4]),
                cue: cue("34.1"),
            },
        ),
        (
            0x23,
            vec![0x00, 0x00, 0x07, 0x00],
            ShowCommand::Complete {
                sequence,
                cue: None,
            },
        ),
        (
            0x24,
            vec![0x00, 0x00, 0x07, 0x00, 0x31],
            ShowCommand::Cancel {
                sequence,
                cue: cue("1"),
            },
        ),
        (
            0x25,
            vec![0x00, 0x00, 0x01, 0x40, 0x07, 0x00],
            ShowCommand::Cancelled {
                status: ShowStatus::COMPLETING,
                sequence,
            },
        ),
        (
            0x26,
            vec![0x00, 0x00, 0x10, 0x40, 0x07, 0x00],
            ShowCommand::Abort {
                status: ShowStatus::DEADMAN_INTERLOCK_NOT_ESTABLISHED,
                sequence,
            },
        ),
    ];
    for (code, data, command) in cases {
        let bytes = framed_message(code, &data);
        let (destination, heard) = message(&bytes);
        assert_eq!(heard.format(), ShowCommandFormat::Turntables);
        assert_eq!(heard.command(), command, "{code:02X}");
        assert_eq!(framed(destination, heard), bytes, "{code:02X}");
    }
    // STANDBY requires a cue number; ABORT has nothing after its sequence number.
    assert_eq!(
        parse(&framed_message(0x20, &[0x00, 0x00, 7, 0, 0, 0, 0, 0])),
        UniversalRead::Malformed
    );
    assert_eq!(
        parse(&framed_message(0x26, &[0x00, 0x00, 0x10, 0x40, 7, 0, 0])),
        UniversalRead::Malformed
    );
}

/// MSC section 2.1 note 2 and section 3.1: the total length of a Show Control message,
/// `F0` and `F7` included, is at most 128 bytes, whatever the command carries before a cue. The
/// bytes of fixed data before the variable text are the specification's: `7F <device_ID> 02
/// <command_format> <command>` and the data the section 5 table gives the command.
#[test]
fn a_message_is_at_most_128_bytes_for_every_command() {
    fn digits(count: usize) -> String {
        "7".repeat(count)
    }
    fn cue_of(count: usize) -> ShowCue {
        ShowCue::new(&digits(count)).unwrap()
    }
    fn field_of(count: usize) -> ShowCueField {
        ShowCueField::new(&digits(count)).unwrap()
    }
    // 7 bytes frame the data (`F0 7F dd 02 cf cmd` and `F7`).
    let framing = 7;
    type Build = Box<dyn Fn(usize) -> ShowCommand>;
    let commands: Vec<(&str, usize, Build)> = vec![
        ("GO", 0, Box::new(move |n| ShowCommand::Go(Some(cue_of(n))))),
        (
            "STOP",
            0,
            Box::new(move |n| ShowCommand::Stop(Some(cue_of(n)))),
        ),
        (
            "RESUME",
            0,
            Box::new(move |n| ShowCommand::Resume(Some(cue_of(n)))),
        ),
        ("LOAD", 0, Box::new(move |n| ShowCommand::Load(cue_of(n)))),
        (
            "GO_OFF",
            0,
            Box::new(move |n| ShowCommand::GoOff(Some(cue_of(n)))),
        ),
        (
            "GO/JAM_CLOCK",
            0,
            Box::new(move |n| ShowCommand::GoJamClock(Some(cue_of(n)))),
        ),
        // The time is five bytes.
        (
            "TIMED_GO",
            5,
            Box::new(move |n| ShowCommand::TimedGo {
                time: time(),
                cue: Some(cue_of(n)),
            }),
        ),
        (
            "STANDBY_+",
            0,
            Box::new(move |n| ShowCommand::StandbyPlus(Some(field_of(n)))),
        ),
        (
            "MTC_CHASE_OFF",
            0,
            Box::new(move |n| ShowCommand::MtcChaseOff(Some(field_of(n)))),
        ),
        (
            "SET_CLOCK",
            5,
            Box::new(move |n| ShowCommand::SetClock {
                time: time(),
                list: Some(field_of(n)),
            }),
        ),
        (
            "OPEN_CUE_LIST",
            0,
            Box::new(move |n| ShowCommand::OpenCueList(field_of(n))),
        ),
        (
            "CLOSE_CUE_PATH",
            0,
            Box::new(move |n| ShowCommand::CloseCuePath(field_of(n))),
        ),
        // Checksum and sequence number (4 bytes), then the cue data `d1` to `d4`.
        (
            "STANDBY",
            8,
            Box::new(move |n| ShowCommand::Standby {
                sequence: u14(1),
                data: u7s([0; 4]),
                cue: cue_of(n),
            }),
        ),
        // Checksum, sequence number and the five-byte time.
        (
            "STANDING_BY",
            9,
            Box::new(move |n| ShowCommand::StandingBy {
                sequence: u14(1),
                max_time: time(),
                cue: Some(cue_of(n)),
            }),
        ),
        (
            "GO_2PC",
            8,
            Box::new(move |n| ShowCommand::Go2pc {
                sequence: u14(1),
                data: u7s([0; 4]),
                cue: cue_of(n),
            }),
        ),
        (
            "COMPLETE",
            4,
            Box::new(move |n| ShowCommand::Complete {
                sequence: u14(1),
                cue: Some(cue_of(n)),
            }),
        ),
        (
            "CANCEL",
            4,
            Box::new(move |n| ShowCommand::Cancel {
                sequence: u14(1),
                cue: cue_of(n),
            }),
        ),
    ];
    for (name, fixed, build) in &commands {
        let room = 128 - framing - fixed;
        // A cue of `room` bytes makes exactly 128 bytes and is written and read back.
        let at_limit = ShowControl::new(ShowCommandFormat::Sound, build(room))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let bytes = framed(Recipient::AllCall, at_limit);
        assert_eq!(bytes.len(), 128, "{name}");
        assert_eq!(message_of(&bytes), at_limit, "{name}");
        // One more byte is 129. A command with data before its cue refuses the message,
        // naming its length; a GO's cue is already the longest a cue holds, so the cue itself
        // is refused.
        if room < SHOW_CUE_MAX_BYTES {
            assert_eq!(
                ShowControl::new(ShowCommandFormat::Sound, build(room + 1)),
                Err(ShowControlError::TooLong { length: 129 }),
                "{name}"
            );
        } else {
            assert_eq!(room, SHOW_CUE_MAX_BYTES, "{name}");
            assert_eq!(ShowCue::new(&digits(room + 1)), Err(ShowCueError::TooLong));
        }
    }
    // A cue or a field alone holds up to what the longest command can: a GO's.
    assert_eq!(SHOW_CUE_MAX_BYTES, 121);
    assert!(ShowCue::new(&digits(SHOW_CUE_MAX_BYTES)).is_ok());
    assert_eq!(
        ShowCue::new(&digits(SHOW_CUE_MAX_BYTES + 1)),
        Err(ShowCueError::TooLong)
    );
    // Delimiters count: 60 + `00` + 61 is 122 bytes with them, and one digit less fits.
    assert!(cue_of(60).with_list(&digits(60)).is_ok());
    assert_eq!(
        cue_of(60).with_list(&digits(61)),
        Err(ShowCueError::TooLong)
    );
    // A message read is held to the same limit: 121 bytes of cue in a GO is read, 122 is not.
    let mut go = vec![0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x01];
    go.extend(std::iter::repeat_n(0x37, SHOW_CUE_MAX_BYTES));
    go.push(0xF7);
    assert_eq!(go.len(), 128);
    assert!(matches!(parse(&go), UniversalRead::Universal(_)));
    go.insert(6, 0x37);
    assert_eq!(go.len(), 129);
    assert_eq!(parse(&go), UniversalRead::Malformed);
    // A STANDBY of 114 bytes of cue is 129 bytes, malformed as read.
    let mut standby = vec![0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x20, 0, 0, 1, 0, 0, 0, 0, 0];
    standby.extend(std::iter::repeat_n(0x37, 113));
    standby.push(0xF7);
    assert_eq!(standby.len(), 128);
    let sum = msc_checksum(0x7F, &standby[4..standby.len() - 1]);
    standby[6..8].copy_from_slice(&sum);
    assert!(matches!(parse(&standby), UniversalRead::Universal(_)));
    standby.insert(14, 0x37);
    assert_eq!(parse(&standby), UniversalRead::Malformed);
}

/// MSC section 6.5, as the text states it: `<command_format> <command> <data>` is an array of
/// two-byte values (the low byte first), padded with a zero to an even count, the checksum's own
/// two bytes zeroed; the values are summed, `<device_ID>` added, and the sum ANDed with `7F7F`.
/// The bytes of the result are sent low first.
fn msc_checksum(device: u8, body: &[u8]) -> [u8; 2] {
    let mut bytes = body.to_vec();
    bytes[2] = 0;
    bytes[3] = 0;
    if bytes.len() % 2 == 1 {
        bytes.push(0);
    }
    let sum: u32 = u32::from(device)
        + bytes
            .chunks(2)
            .map(|pair| u32::from(pair[0]) | u32::from(pair[1]) << 8)
            .sum::<u32>();
    let word = (sum & 0x7F7F) as u16;
    word.to_le_bytes()
}

/// MSC section 6.5, worked by hand for one STANDBY to device 05, command format `7F`
/// (all types), sequence number `1234h`, cue data `d1..d4` all 0 and the cue `1`.
///
/// ```text
/// bytes after `02`:  7F 20 [cc cc] 34 24 00 00 00 00 31      (11 bytes, a zero is appended)
/// two-byte values:   207F, 0000, 2434, 0000, 0000, 0031      (low byte first)
/// sum:               207F + 2434 = 44B3; + 0031 = 44E4
/// plus <device_ID>:  44E4 + 05 = 44E9
/// and 7F7F:          4469
/// ```
///
/// The checksum bytes, low first, are `69 44`. The sequence number `1234h` is `34 24`: its
/// low seven bits and then its high seven.
#[test]
fn a_standby_checksum_is_the_spec_sum_of_two_byte_values() {
    let message = ShowControl::new(
        ShowCommandFormat::AllTypes,
        ShowCommand::Standby {
            sequence: u14(0x1234),
            data: u7s([0; 4]),
            cue: cue("1"),
        },
    )
    .unwrap();
    let destination = Recipient::Device(SysexDeviceId::new(5).unwrap());
    let expected = [
        0xF0, 0x7F, 0x05, 0x02, 0x7F, 0x20, 0x69, 0x44, 0x34, 0x24, 0, 0, 0, 0, 0x31, 0xF7,
    ];
    assert_eq!(framed(destination, message), expected);
    assert_eq!(message_of_to(&expected), (destination, message));
    // The test's own arithmetic is the same.
    assert_eq!(
        msc_checksum(5, &expected[4..expected.len() - 1]),
        [0x69, 0x44]
    );
}

/// MSC section 6.5: a receiver recomputes the checksum and compares it; a message whose
/// checksum does not hold is a `BadChecksum` naming the sum it should be and the one it carried.
#[test]
fn a_corrupted_two_phase_message_reads_as_a_bad_checksum() {
    let good = [
        0xF0, 0x7F, 0x05, 0x02, 0x7F, 0x20, 0x69, 0x44, 0x34, 0x24, 0, 0, 0, 0, 0x31, 0xF7,
    ];
    let destination = Recipient::Device(SysexDeviceId::new(5).unwrap());
    // Every other byte of the message, changed to another value that still parses, is a mismatch:
    // a data byte, the cue, the sequence number, the command format, and the device.
    for (at, changed) in [(8, 0x35), (10, 0x01), (14, 0x32), (4, 0x01), (2, 0x06)] {
        let mut bytes = good;
        bytes[at] = changed;
        let UniversalRead::BadChecksum(BadChecksum {
            destination: heard,
            expected,
            found,
        }) = parse(&bytes)
        else {
            panic!("byte {at}: {:?}", parse(&bytes));
        };
        // The checksum the bytes make is the spec's, whatever the checksum field says.
        let device = bytes[2];
        let sum = msc_checksum(device, &bytes[4..bytes.len() - 1]);
        let make = |sum: [u8; 2]| {
            Checksum::TwoPhase(ShowChecksum::from_bytes(
                U7::new(sum[0]).unwrap(),
                U7::new(sum[1]).unwrap(),
            ))
        };
        assert_eq!(expected, make(sum), "byte {at}");
        assert_eq!(found, make([0x69, 0x44]), "byte {at}");
        assert_eq!(heard, Recipient::from(U7::new(device).unwrap()));
    }
    // A corrupted checksum byte is the same.
    let mut bytes = good;
    bytes[6] = 0x6A;
    assert!(matches!(parse(&bytes), UniversalRead::BadChecksum(_)));
    assert_eq!(
        destination,
        Recipient::Device(SysexDeviceId::new(5).unwrap())
    );
    // A message that is not a two-phase one has no checksum to fail: GO with any bytes.
    assert!(matches!(
        parse(&[0xF0, 0x7F, 0x05, 0x02, 0x7F, 0x01, 0x31, 0xF7]),
        UniversalRead::Universal(_)
    ));
}

/// MSC section 6.5: the checksum is two bytes, each 7-bit, the sum masked with `7F7F`: it is no
/// 14-bit number, and one with a bit above the seventh of either byte is no checksum.
#[test]
fn a_checksum_is_two_seven_bit_bytes() {
    let checksum = ShowChecksum::new(0x7F7F).unwrap();
    assert_eq!(checksum.to_bytes().map(|b| b.get()), [0x7F, 0x7F]);
    assert_eq!(
        ShowChecksum::from_bytes(U7::new(0x01).unwrap(), U7::new(0x02).unwrap()).get(),
        0x0201
    );
    for raw in [0x0080, 0x8000, 0x7F80, 0xFFFF] {
        assert!(ShowChecksum::new(raw).is_none(), "{raw:#06X}");
    }
}

fn message_of(bytes: &[u8]) -> ShowControl {
    message(bytes).1
}

fn message_of_to(bytes: &[u8]) -> (Recipient, ShowControl) {
    message(bytes)
}

mod properties {
    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed};

    fn config() -> Config {
        Config {
            cases: 512,
            failure_persistence: None,
            rng_seed: RngSeed::Fixed(0x4d53_4300_0001),
            ..Config::default()
        }
    }

    fn digits(max: usize) -> impl Strategy<Value = String> {
        proptest::string::string_regex(&format!("[0-9.]{{1,{max}}}")).unwrap()
    }

    fn cue_strategy() -> impl Strategy<Value = ShowCue> {
        (
            digits(30),
            proptest::option::of((digits(30), proptest::option::of(digits(30)))),
        )
            .prop_map(|(number, rest)| {
                let cue = ShowCue::new(&number).unwrap();
                match rest {
                    None => cue,
                    Some((list, None)) => cue.with_list(&list).unwrap(),
                    Some((list, Some(path))) => {
                        cue.with_list(&list).unwrap().with_path(&path).unwrap()
                    }
                }
            })
    }

    fn field_strategy() -> impl Strategy<Value = ShowCueField> {
        digits(60).prop_map(|text| ShowCueField::new(&text).unwrap())
    }

    fn time_strategy() -> impl Strategy<Value = ShowTime> {
        (
            prop::sample::select(MtcRate::ALL.to_vec()),
            (0u8..24, 0u8..60, 0u8..60, 0u8..24),
            (any::<bool>(), any::<bool>()),
            prop_oneof![
                (0u8..100).prop_map(|n| MmcTimeTail::Subframes(MmcSubframes::new(n).unwrap())),
                (any::<bool>(), any::<bool>(), any::<bool>()).prop_map(
                    |(estimated, invalid, field_one)| {
                        MmcTimeTail::Status(MmcCodeStatus {
                            estimated,
                            invalid,
                            field_one,
                            no_time_code: false,
                        })
                    }
                ),
            ],
        )
            .prop_map(|(rate, (h, m, s, f), (color, negative), tail)| {
                let label = MmcTimeLabel::new(MtcTimeCode::new(rate, h, m, s, f).unwrap())
                    .with_color_frame(color)
                    .with_sign(if negative {
                        MmcSign::Negative
                    } else {
                        MmcSign::Positive
                    });
                ShowTime::new(MmcTimeCode { label, tail }).unwrap()
            })
    }

    fn u14s() -> impl Strategy<Value = U14> {
        (0u16..0x4000).prop_map(u14)
    }

    fn data() -> impl Strategy<Value = [U7; 4]> {
        prop::array::uniform4(0u8..128).prop_map(u7s)
    }

    fn command() -> impl Strategy<Value = ShowCommand> {
        let opt_cue = || proptest::option::of(cue_strategy());
        let opt_field = || proptest::option::of(field_strategy());
        prop_oneof![
            opt_cue().prop_map(ShowCommand::Go),
            opt_cue().prop_map(ShowCommand::GoOff),
            cue_strategy().prop_map(ShowCommand::Load),
            (time_strategy(), opt_cue()).prop_map(|(time, cue)| ShowCommand::TimedGo { time, cue }),
            (u14s(), u14s(), proptest::option::of(time_strategy())).prop_map(
                |(control, value, time)| ShowCommand::Set {
                    control,
                    value,
                    time
                }
            ),
            (0u8..128).prop_map(|n| ShowCommand::Fire(U7::new(n).unwrap())),
            opt_field().prop_map(ShowCommand::StartClock),
            (time_strategy(), opt_field())
                .prop_map(|(time, list)| ShowCommand::SetClock { time, list }),
            field_strategy().prop_map(ShowCommand::OpenCuePath),
            (u14s(), data(), cue_strategy()).prop_map(|(sequence, data, cue)| {
                ShowCommand::Standby {
                    sequence,
                    data,
                    cue,
                }
            }),
            (u14s(), time_strategy(), opt_cue()).prop_map(|(sequence, max_time, cue)| {
                ShowCommand::StandingBy {
                    sequence,
                    max_time,
                    cue,
                }
            }),
            ((0u8..128, 0u8..128), u14s()).prop_map(|((s1, s2), sequence)| {
                let [s1, s2] = u7s([s1, s2]);
                ShowCommand::Abort {
                    status: ShowStatus::from_bytes(s1, s2),
                    sequence,
                }
            }),
        ]
    }

    fn format() -> impl Strategy<Value = ShowCommandFormat> {
        prop::sample::select(vec![
            ShowCommandFormat::Lighting,
            ShowCommandFormat::Sound,
            ShowCommandFormat::Pyro,
            ShowCommandFormat::AllTypes,
        ])
    }

    proptest! {
        #![proptest_config(config())]

        /// What is written reads back as the same message, to every kind of recipient.
        #[test]
        fn a_written_message_reads_back(format in format(), command in command(), device in 0u8..128) {
            let destination = Recipient::from(U7::new(device).unwrap());
            let message = ShowControl::new(format, command).unwrap();
            let bytes = framed(destination, message);
            prop_assert!(bytes.len() <= 128);
            prop_assert_eq!(parse(&bytes), UniversalRead::Universal(Addressed {
                destination,
                message: Universal::ShowControl(message),
            }));
        }
    }
}
