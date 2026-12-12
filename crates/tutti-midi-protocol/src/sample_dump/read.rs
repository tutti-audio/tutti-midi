//! The Sample Dump grammar: the bytes after the Non-Real Time header `7E <device ID>` as a
//! [`SampleDump`] and the checksum byte of a data packet, built from `winnow` combinators.
//!
//! ```text
//! sample_dump := 01 u14 fmt le3 le3 le3 le3 loop_type             -- Dump Header
//!              | 02 u7 u7{120} u7                                  -- Data Packet, then checksum
//!              | 03 u14                                            -- Dump Request
//!              | 7B..7F u7                                         -- handshake
//!              | 05 ( 01 u14 target loop_type le3 le3              -- loop point
//!                   | 02 u14 target                                -- loop request
//!                   | 03 u14 u7 u7{tt} u7 u7{nn}                   -- sample name
//!                   | 04 u14                                       -- name request
//!                   | 05 u14 fmt le4 le4 le5 le5 le5 ext_type ch   -- extended header
//!                   | 06 u14 target ext_type le5 le5               -- extended loop point
//!                   | 07 u14 target )                              -- extended loop request
//! target      := u14                                               -- 3FFF is all loops
//! leN         := N * u7, least significant first
//! ```

use winnow::Parser;
use winnow::combinator::{alt, fail, preceded};
use winnow::token::{any, literal};

use tutti_ump::{U7, U28};

use super::{
    ExtendedDumpHeader, ExtendedLoopTransmission, ExtendedLoopType, Handshake, HandshakeKind,
    LongSampleIndex, LoopNumber, LoopRequest, LoopTarget, LoopTransmission, SAMPLE_PACKET_BYTES,
    SampleChannels, SampleDataPacket, SampleDump, SampleDumpHeader, SampleFormat, SampleIndex,
    SampleLoopType, SampleName, SamplePeriod, SampleRate, SampleText,
};
use crate::universal::read::{Res, u7, u14};

/// `N` data bytes as one value, least significant first (M1 p.37: "LSB first").
fn le<const N: usize>(input: &mut &[u8]) -> Res<u64> {
    let mut value = 0u64;
    for place in 0..N {
        value |= u64::from(u7.parse_next(input)?.get()) << (7 * place);
    }
    Ok(value)
}

fn format(input: &mut &[u8]) -> Res<SampleFormat> {
    any.verify_map(SampleFormat::new).parse_next(input)
}

fn index(input: &mut &[u8]) -> Res<SampleIndex> {
    le::<3>
        .verify_map(|value| SampleIndex::new(u32::try_from(value).ok()?))
        .parse_next(input)
}

fn long_index(input: &mut &[u8]) -> Res<LongSampleIndex> {
    le::<5>.verify_map(LongSampleIndex::new).parse_next(input)
}

fn loop_type(input: &mut &[u8]) -> Res<SampleLoopType> {
    any.verify_map(SampleLoopType::from_wire).parse_next(input)
}

fn extended_loop_type(input: &mut &[u8]) -> Res<ExtendedLoopType> {
    any.verify_map(ExtendedLoopType::from_wire)
        .parse_next(input)
}

/// `bb bb`: a loop number, or `7F 7F` for every loop.
fn target(input: &mut &[u8]) -> Res<LoopTarget> {
    u14.map(|raw| LoopNumber::new(raw.get()).map_or(LoopTarget::All, LoopTarget::Loop))
        .parse_next(input)
}

fn rate_part(input: &mut &[u8]) -> Res<U28> {
    le::<4>
        .verify_map(|value| U28::new(u32::try_from(value).ok()?))
        .parse_next(input)
}

fn header(input: &mut &[u8]) -> Res<SampleDumpHeader> {
    let (sample, format, period) = (
        u14,
        format,
        le::<3>.verify_map(|value| SamplePeriod::new(u32::try_from(value).ok()?)),
    )
        .parse_next(input)?;
    let (length, loop_start, loop_end, loop_type) =
        (index, index, index, loop_type).parse_next(input)?;
    Ok(SampleDumpHeader {
        sample,
        format,
        period,
        length,
        loop_start,
        loop_end,
        loop_type,
    })
}

/// `kk` and 120 bytes, and the checksum that follows them.
fn packet(input: &mut &[u8]) -> Res<(SampleDataPacket, U7)> {
    let number = u7.parse_next(input)?;
    let mut packet = SampleDataPacket::new(number);
    for slot in &mut packet.data {
        *slot = u7.parse_next(input)?;
    }
    let checksum = u7.parse_next(input)?;
    Ok((packet, checksum))
}

fn handshake(input: &mut &[u8]) -> Res<Handshake> {
    let kind = any.verify_map(HandshakeKind::from_wire).parse_next(input)?;
    let packet = u7.parse_next(input)?;
    Ok(Handshake { kind, packet })
}

fn text(input: &mut &[u8]) -> Res<SampleText> {
    let length = u7.parse_next(input)?.get();
    let mut text = SampleText::empty();
    for _ in 0..length {
        let byte = u7.parse_next(input)?;
        if !text.0.push(byte) {
            return fail.parse_next(input);
        }
    }
    Ok(text)
}

fn extended_header(input: &mut &[u8]) -> Res<ExtendedDumpHeader> {
    let (sample, format, integer, fraction) =
        (u14, format, rate_part, rate_part).parse_next(input)?;
    let (length, loop_start, loop_end) = (long_index, long_index, long_index).parse_next(input)?;
    let (loop_type, channels) =
        (extended_loop_type, any.verify_map(SampleChannels::new)).parse_next(input)?;
    Ok(ExtendedDumpHeader {
        sample,
        format,
        rate: SampleRate { integer, fraction },
        length,
        loop_start,
        loop_end,
        loop_type,
        channels,
    })
}

/// `05` and its sub-ID#2.
fn extension(input: &mut &[u8]) -> Res<SampleDump> {
    literal(0x05_u8).parse_next(input)?;
    let sub = any.parse_next(input)?;
    Ok(match sub {
        0x01 => {
            let (sample, target, loop_type, start, end) =
                (u14, target, loop_type, index, index).parse_next(input)?;
            SampleDump::LoopPoint(LoopTransmission {
                sample,
                target,
                loop_type,
                start,
                end,
            })
        }
        0x02 => {
            let (sample, target) = (u14, target).parse_next(input)?;
            SampleDump::LoopRequest(LoopRequest { sample, target })
        }
        0x03 => {
            let sample = u14.parse_next(input)?;
            let (tag, name) = (text, text).parse_next(input)?;
            SampleDump::Name(SampleName { sample, tag, name })
        }
        0x04 => SampleDump::NameRequest(u14.parse_next(input)?),
        0x05 => SampleDump::ExtendedHeader(extended_header.parse_next(input)?),
        0x06 => {
            let (sample, target, loop_type, start, end) =
                (u14, target, extended_loop_type, long_index, long_index).parse_next(input)?;
            SampleDump::ExtendedLoopPoint(ExtendedLoopTransmission {
                sample,
                target,
                loop_type,
                start,
                end,
            })
        }
        0x07 => {
            let (sample, target) = (u14, target).parse_next(input)?;
            SampleDump::ExtendedLoopRequest(LoopRequest { sample, target })
        }
        _ => return fail.parse_next(input),
    })
}

/// What a Sample Dump message read, and the checksum byte it carried if it has one to check.
pub(crate) fn parse(input: &mut &[u8]) -> Res<(SampleDump, Option<U7>)> {
    alt((
        preceded(literal(0x01_u8), header).map(|header| (SampleDump::Header(header), None)),
        preceded(literal(0x02_u8), packet)
            .map(|(packet, checksum)| (SampleDump::Packet(packet), Some(checksum))),
        preceded(literal(0x03_u8), u14).map(|sample| (SampleDump::Request(sample), None)),
        handshake.map(|handshake| (SampleDump::Handshake(handshake), None)),
        extension.map(|message| (message, None)),
    ))
    .parse_next(input)
}

/// Whether the sub-IDs of a Non-Real Time payload (the first, and the second when one
/// follows) are ones [`parse`] reads, whatever follows them.
pub(crate) fn reads(first: u8, second: Option<u8>) -> bool {
    match first {
        0x01..=0x03 | 0x7B..=0x7F => true,
        0x05 => second.is_none_or(|sub| (0x01..=0x07).contains(&sub)),
        _ => false,
    }
}

const _: () = assert!(SAMPLE_PACKET_BYTES == 120);
