//! The Notation Information grammar: the bytes after the Real Time header `7F <device ID>` as a
//! [`Notation`], built from `winnow` combinators.
//!
//! ```text
//! notation := 03 ( 01 u14                                     -- Bar Number
//!                | 02 signature | 42 signature )               -- Time Signature, immediate, delayed
//! signature := ln nn dd cc bb ( nn dd ){(ln - 4) / 2}          -- ln counts the bytes after it
//! ```
//!
//! `ln` must be `4` plus an even number and equal the bytes that follow it (M1 p.55: "the
//! additional data must always be in pairs").

use winnow::Parser;
use winnow::combinator::fail;
use winnow::token::{any, literal};

use super::{
    BarNumber, MAX_ADDITIONAL_PAIRS, MeterPair, Notation, NotationTimeSignature, SignatureTiming,
};
use crate::universal::read::{Res, u7, u14};

fn pair(input: &mut &[u8]) -> Res<MeterPair> {
    (u7, u7)
        .map(|(numerator, denominator)| MeterPair {
            numerator,
            denominator,
        })
        .parse_next(input)
}

/// `ln nn dd cc bb [nn dd ...]`.
fn signature(timing: SignatureTiming) -> impl FnMut(&mut &[u8]) -> Res<NotationTimeSignature> {
    move |input: &mut &[u8]| {
        let length = usize::from(u7.parse_next(input)?.get());
        if length < 4 || length % 2 != 0 || input.len() != length {
            return fail.parse_next(input);
        }
        let (meter, clocks_per_click, thirty_seconds_per_quarter) =
            (pair, u7, u7).parse_next(input)?;
        let mut signature =
            NotationTimeSignature::new(timing, meter, clocks_per_click, thirty_seconds_per_quarter);
        for _ in 0..(length - 4) / 2 {
            let next = pair.parse_next(input)?;
            match signature.with_pair(next) {
                Some(more) => signature = more,
                None => return fail.parse_next(input),
            }
        }
        Ok(signature)
    }
}

/// `03` and its sub-ID#2.
pub(crate) fn parse(input: &mut &[u8]) -> Res<Notation> {
    literal(0x03_u8).parse_next(input)?;
    match any.parse_next(input)? {
        0x01 => u14
            .map(|raw| Notation::BarNumber(BarNumber::from(raw)))
            .parse_next(input),
        0x02 => signature(SignatureTiming::Immediate)
            .map(Notation::TimeSignature)
            .parse_next(input),
        0x42 => signature(SignatureTiming::Delayed)
            .map(Notation::TimeSignature)
            .parse_next(input),
        _ => fail.parse_next(input),
    }
}

/// Whether the sub-ID#2 `second` of a sub-ID#1 `03` message is one [`parse`] reads.
pub(crate) fn reads(second: Option<u8>) -> bool {
    second.is_none_or(|sub| matches!(sub, 0x01 | 0x02 | 0x42))
}

const _: () = assert!(4 + 2 * MAX_ADDITIONAL_PAIRS <= 127);
