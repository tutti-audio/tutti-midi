//! The Show Control grammar: the bytes after the Real Time header `7F <device_ID>` as a
//! [`ShowControl`], built from `winnow` combinators.
//!
//! ```text
//! show_control := 02 command_format command [cc cc]              -- at most 121 bytes after 02 cf cmd;
//!                                                                -- cc cc, the checksum, for 20..26
//! cue          := number [ 00 list [ 00 path ] ] 00*             -- digits and `.`, as ASCII
//! opt_cue      := cue | 00*                                      -- none sent
//! field        := digits 00* | 00*                               -- a list or a path, optionally
//! time         := hr mn sc fr ff|st                              -- five bytes
//! seq          := nn nn                                          -- sequence number, LSB first
//! command      := 01 opt_cue | 02 opt_cue | 03 opt_cue           -- GO, STOP, RESUME
//!               | 04 time opt_cue | 05 cue                        -- TIMED_GO, LOAD
//!               | 06 u14 u14 [time] | 07 u7                       -- SET, FIRE
//!               | 08 | 09 | 0A | 0B opt_cue                       -- ALL_OFF, RESTORE, RESET, GO_OFF
//!               | 10 opt_cue | 11..17 field | 18 time field       -- clock commands
//!               | 19 field | 1A field                             -- MTC_CHASE_ON, MTC_CHASE_OFF
//!               | 1B..1E field                                    -- open and close list and path
//!               | 20 seq u7{4} cue | 21 seq time opt_cue        -- STANDBY, STANDING_BY
//!               | 22 seq u7{4} cue | 23 seq opt_cue             -- GO_2PC, COMPLETE
//!               | 24 seq cue | 25 status nn | 26 status nn      -- CANCEL, CANCELLED, ABORT
//! ```
//!
//! A receiver accepts more than one delimiter, also directly before `F7` (section 3.1), so
//! trailing `00` bytes read as none. A number is required when a list is sent and a list
//! when a path is: a cue that sends a list or a path without them does not match.

use winnow::Parser;
use winnow::combinator::{fail, opt, preceded, repeat};
use winnow::token::{any, literal, take, take_while};

use tutti_ump::U7;

use super::{
    SHOW_CONTROL_MAX_PAYLOAD, ShowChecksum, ShowCommand, ShowCommandFormat, ShowControl, ShowCue,
    ShowCueField, ShowStatus, ShowTime,
};
use crate::universal::read::{Res, u7, u14};

/// The data bytes a command holds after `02 <command_format> <command>`, with the header
/// `7F <device_ID>` and the three bytes before them inside the payload's 126.
const MAX_DATA: usize = SHOW_CONTROL_MAX_PAYLOAD - 5;

/// The bytes of one cue field: ASCII digits and decimal points, or none.
fn cue_bytes<'i>(input: &mut &'i [u8]) -> Res<&'i [u8]> {
    take_while(0.., |byte: u8| byte.is_ascii_digit() || byte == b'.').parse_next(input)
}

/// Any number of delimiters, which a receiver accepts after a field.
fn delimiters(input: &mut &[u8]) -> Res<()> {
    repeat(0.., literal(0x00_u8)).parse_next(input)
}

/// `<Q_number> 00 <Q_list> 00 <Q_path>`, each optional after the number; none sent is `None`.
fn optional_cue(input: &mut &[u8]) -> Res<Option<ShowCue>> {
    let field_after_delimiter = || opt(preceded(literal(0x00_u8), cue_bytes));
    let (number, list, path) =
        (cue_bytes, field_after_delimiter(), field_after_delimiter()).parse_next(input)?;
    delimiters.parse_next(input)?;
    let (list, path) = (list.unwrap_or_default(), path.unwrap_or_default());
    if number.is_empty() && list.is_empty() && path.is_empty() {
        return Ok(None);
    }
    match ShowCue::from_wire(number, list, path) {
        Ok(cue) => Ok(Some(cue)),
        Err(_) => fail.parse_next(input),
    }
}

fn cue(input: &mut &[u8]) -> Res<ShowCue> {
    optional_cue.verify_map(|cue| cue).parse_next(input)
}

/// A list or a path alone, none sent being `None`.
fn optional_field(input: &mut &[u8]) -> Res<Option<ShowCueField>> {
    let bytes = cue_bytes.parse_next(input)?;
    delimiters.parse_next(input)?;
    if bytes.is_empty() {
        return Ok(None);
    }
    match ShowCueField::from_bytes(bytes) {
        Ok(field) => Ok(Some(field)),
        Err(_) => fail.parse_next(input),
    }
}

fn field(input: &mut &[u8]) -> Res<ShowCueField> {
    optional_field.verify_map(|field| field).parse_next(input)
}

fn time(input: &mut &[u8]) -> Res<ShowTime> {
    take(5usize)
        .verify_map(|bytes: &[u8]| ShowTime::from_wire(bytes))
        .parse_next(input)
}

/// `cc cc`: the checksum, the low byte first.
fn checksum(input: &mut &[u8]) -> Res<ShowChecksum> {
    (u7, u7)
        .map(|(first, second)| ShowChecksum::from_bytes(first, second))
        .parse_next(input)
}

/// `d1 d2 d3 d4`.
fn cue_data(input: &mut &[u8]) -> Res<[U7; 4]> {
    (u7, u7, u7, u7)
        .map(|(a, b, c, d)| [a, b, c, d])
        .parse_next(input)
}

/// `s1 s2`.
fn status(input: &mut &[u8]) -> Res<ShowStatus> {
    (u7, u7)
        .map(|(s1, s2)| ShowStatus::from_bytes(s1, s2))
        .parse_next(input)
}

/// The command of `code` and its data, to the end of the message.
fn command(input: &mut &[u8], code: u8) -> Res<ShowCommand> {
    Ok(match code {
        0x01 => ShowCommand::Go(optional_cue.parse_next(input)?),
        0x02 => ShowCommand::Stop(optional_cue.parse_next(input)?),
        0x03 => ShowCommand::Resume(optional_cue.parse_next(input)?),
        0x04 => {
            let time = time.parse_next(input)?;
            ShowCommand::TimedGo {
                time,
                cue: optional_cue.parse_next(input)?,
            }
        }
        0x05 => ShowCommand::Load(cue.parse_next(input)?),
        0x06 => {
            let (control, value) = (u14, u14).parse_next(input)?;
            let time = if input.is_empty() {
                None
            } else {
                Some(time.parse_next(input)?)
            };
            ShowCommand::Set {
                control,
                value,
                time,
            }
        }
        0x07 => ShowCommand::Fire(u7.parse_next(input)?),
        0x08 => ShowCommand::AllOff,
        0x09 => ShowCommand::Restore,
        0x0A => ShowCommand::Reset,
        0x0B => ShowCommand::GoOff(optional_cue.parse_next(input)?),
        0x10 => ShowCommand::GoJamClock(optional_cue.parse_next(input)?),
        0x11 => ShowCommand::StandbyPlus(optional_field.parse_next(input)?),
        0x12 => ShowCommand::StandbyMinus(optional_field.parse_next(input)?),
        0x13 => ShowCommand::SequencePlus(optional_field.parse_next(input)?),
        0x14 => ShowCommand::SequenceMinus(optional_field.parse_next(input)?),
        0x15 => ShowCommand::StartClock(optional_field.parse_next(input)?),
        0x16 => ShowCommand::StopClock(optional_field.parse_next(input)?),
        0x17 => ShowCommand::ZeroClock(optional_field.parse_next(input)?),
        0x18 => {
            let time = time.parse_next(input)?;
            ShowCommand::SetClock {
                time,
                list: optional_field.parse_next(input)?,
            }
        }
        0x19 => ShowCommand::MtcChaseOn(optional_field.parse_next(input)?),
        0x1A => ShowCommand::MtcChaseOff(optional_field.parse_next(input)?),
        0x1B => ShowCommand::OpenCueList(field.parse_next(input)?),
        0x1C => ShowCommand::CloseCueList(field.parse_next(input)?),
        0x1D => ShowCommand::OpenCuePath(field.parse_next(input)?),
        0x1E => ShowCommand::CloseCuePath(field.parse_next(input)?),
        0x20 => {
            let (sequence, data) = (u14, cue_data).parse_next(input)?;
            ShowCommand::Standby {
                sequence,
                data,
                cue: cue.parse_next(input)?,
            }
        }
        0x21 => {
            let (sequence, max_time) = (u14, time).parse_next(input)?;
            ShowCommand::StandingBy {
                sequence,
                max_time,
                cue: optional_cue.parse_next(input)?,
            }
        }
        0x22 => {
            let (sequence, data) = (u14, cue_data).parse_next(input)?;
            ShowCommand::Go2pc {
                sequence,
                data,
                cue: cue.parse_next(input)?,
            }
        }
        0x23 => {
            let sequence = u14.parse_next(input)?;
            ShowCommand::Complete {
                sequence,
                cue: optional_cue.parse_next(input)?,
            }
        }
        0x24 => {
            let sequence = u14.parse_next(input)?;
            ShowCommand::Cancel {
                sequence,
                cue: cue.parse_next(input)?,
            }
        }
        0x25 => {
            let (status, sequence) = (status, u14).parse_next(input)?;
            ShowCommand::Cancelled { status, sequence }
        }
        0x26 => {
            let (status, sequence) = (status, u14).parse_next(input)?;
            ShowCommand::Abort { status, sequence }
        }
        _ => return fail.parse_next(input),
    })
}

/// Whether a command code carries a checksum: the two-phase commit messages.
const fn has_checksum(code: u8) -> bool {
    matches!(code, 0x20..=0x26)
}

/// `02 <command_format> <command> <data>`, to the end of the message, and the checksum a
/// two-phase commit message carried, for the caller to verify.
pub(crate) fn parse(input: &mut &[u8]) -> Res<(ShowControl, Option<ShowChecksum>)> {
    literal(0x02_u8).parse_next(input)?;
    let format = any
        .verify_map(ShowCommandFormat::from_wire)
        .parse_next(input)?;
    let code = any.parse_next(input)?;
    if input.len() > MAX_DATA {
        return fail.parse_next(input);
    }
    let found = if has_checksum(code) {
        Some(checksum.parse_next(input)?)
    } else {
        None
    };
    let command = command(input, code)?;
    // The data fits 121 bytes, so the message does too.
    Ok((ShowControl { format, command }, found))
}

/// Whether `format` and `command` (the bytes after `02`) are ones the grammar reads: a
/// command_format of the index list and a command of its three tables.
pub(crate) fn reads(format: u8, command: Option<u8>) -> bool {
    ShowCommandFormat::from_wire(format).is_some()
        && command
            .is_none_or(|code| matches!(code, 0x01..=0x0B | 0x10..=0x1E) || has_checksum(code))
}
