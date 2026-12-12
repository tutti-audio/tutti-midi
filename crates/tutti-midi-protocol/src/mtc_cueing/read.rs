//! The MTC Cueing grammar: the bytes after the Universal header `<class> <device ID>` as an
//! [`MtcSetUp`] or an [`MtcCueing`], built from `winnow` combinators.
//!
//! ```text
//! set_up  := 04 st time number info?                     -- Non-Real Time
//! cueing  := 05 st number info?                          -- Real Time
//! time    := hr mn sc fr ff
//! number  := sl sm                                       -- 14 bits, LSB first
//! info    := nibble*                                     -- 0000nnnn, at most 128; types 07 08 0C 0E
//! st      := 00 (special: sl 00) | 01 02 05 06 07 08 0B 0C 0E | 03 04 09 0A 0D (set-up only)
//! ```

use winnow::Parser;
use winnow::combinator::fail;
use winnow::token::{any, literal};

use tutti_ump::{U4, U7};

use super::{CueInfo, MtcCueTime, MtcCueing, MtcEvent, MtcSetUp, MtcSetUpAction, MtcSpecial};
use crate::machine_control::MmcSubframes;
use crate::universal::MtcTimeCode;
use crate::universal::read::{Res, u7, u14};

fn time(input: &mut &[u8]) -> Res<MtcCueTime> {
    (u7, u7, u7, u7, any.verify_map(MmcSubframes::new))
        .verify_map(|(hr, mn, sc, fr, subframes)| {
            Some(MtcCueTime {
                time_code: MtcTimeCode::from_hours_byte(hr.get(), mn.get(), sc.get(), fr.get())?,
                subframes,
            })
        })
        .parse_next(input)
}

/// The rest of the message as nibbles.
fn info(input: &mut &[u8]) -> Res<CueInfo> {
    let mut info = CueInfo::empty();
    while !input.is_empty() {
        let nibble = any.verify_map(U4::new).parse_next(input)?;
        if !info.push(nibble) {
            return fail.parse_next(input);
        }
    }
    Ok(info)
}

/// The event of type `st` (an event type both forms have), its number and information.
fn event(input: &mut &[u8], st: u8) -> Res<MtcEvent> {
    let number = u14.parse_next(input)?;
    Ok(match st {
        0x01 => MtcEvent::PunchIn(number),
        0x02 => MtcEvent::PunchOut(number),
        0x05 => MtcEvent::EventStart(number),
        0x06 => MtcEvent::EventStop(number),
        0x07 => MtcEvent::EventStartWithInfo(number, info.parse_next(input)?),
        0x08 => MtcEvent::EventStopWithInfo(number, info.parse_next(input)?),
        0x0B => MtcEvent::CuePoint(number),
        0x0C => MtcEvent::CuePointWithInfo(number, info.parse_next(input)?),
        0x0E => MtcEvent::EventName(number, info.parse_next(input)?),
        _ => return fail.parse_next(input),
    })
}

/// `sl sm` of a Special event: `sl` the code and `sm` zero.
fn special(input: &mut &[u8]) -> Res<MtcSpecial> {
    let (code, zero): (U7, U7) = (u7, u7).parse_next(input)?;
    match (MtcSpecial::from_wire(code.get()), zero.get()) {
        (Some(special), 0) => Ok(special),
        _ => fail.parse_next(input),
    }
}

/// `04 st time number info?`.
pub(crate) fn parse_set_up(input: &mut &[u8]) -> Res<MtcSetUp> {
    literal(0x04_u8).parse_next(input)?;
    let st = any.parse_next(input)?;
    let time = time.parse_next(input)?;
    let action = match st {
        0x00 => MtcSetUpAction::Special(special.parse_next(input)?),
        0x03 => MtcSetUpAction::DeletePunchIn(u14.parse_next(input)?),
        0x04 => MtcSetUpAction::DeletePunchOut(u14.parse_next(input)?),
        0x09 => MtcSetUpAction::DeleteEventStart(u14.parse_next(input)?),
        0x0A => MtcSetUpAction::DeleteEventStop(u14.parse_next(input)?),
        0x0D => MtcSetUpAction::DeleteCuePoint(u14.parse_next(input)?),
        _ => MtcSetUpAction::Event(event(input, st)?),
    };
    Ok(MtcSetUp { time, action })
}

/// `05 st number info?`.
pub(crate) fn parse_cueing(input: &mut &[u8]) -> Res<MtcCueing> {
    literal(0x05_u8).parse_next(input)?;
    let st = any.parse_next(input)?;
    if st == 0x00 {
        return match special.parse_next(input)? {
            MtcSpecial::SystemStop => Ok(MtcCueing::SystemStop),
            _ => fail.parse_next(input),
        };
    }
    Ok(MtcCueing::Event(event(input, st)?))
}

/// Whether the Special code `code` and `zero` (the bytes `sl sm`, when present) are not
/// reserved: `sl` is one of `allowed` and `sm` is zero.
fn special_is_read(code: Option<u8>, zero: Option<u8>, allowed: &[u8]) -> bool {
    code.is_none_or(|code| allowed.contains(&code)) && zero.is_none_or(|zero| zero == 0)
}

/// Whether the Non-Real Time payload `7E <device> 04 st time sl sm ...` is a Set-Up this
/// grammar reads, whatever follows: a type of `00` to `0E` and, for a Special, a code of
/// `00` to `05`.
pub(crate) fn reads_set_up(payload: &[u8]) -> bool {
    match payload.get(3) {
        None => true,
        Some(0x00) => special_is_read(
            payload.get(9).copied(),
            payload.get(10).copied(),
            &[0, 1, 2, 3, 4, 5],
        ),
        Some(st) => *st <= 0x0E,
    }
}

/// Whether the Real Time payload `7F <device> 05 st sl sm ...` is a cueing message this grammar
/// reads: a type that is not reserved and, for a Special, System Stop.
pub(crate) fn reads_cueing(payload: &[u8]) -> bool {
    match payload.get(3) {
        None => true,
        Some(0x00) => special_is_read(payload.get(4).copied(), payload.get(5).copied(), &[4]),
        Some(st) => matches!(st, 0x01 | 0x02 | 0x05..=0x08 | 0x0B | 0x0C | 0x0E),
    }
}
