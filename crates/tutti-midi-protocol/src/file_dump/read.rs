//! The File Dump grammar: the bytes after the Non-Real Time header `7E <device ID>` as a
//! [`FileDump`] and the checksum byte of a data packet, built from `winnow` combinators.
//!
//! ```text
//! file_dump := 07 ( 01 ss type le4 name          -- Header
//!                 | 02 u7 count u7{count+1} u7   -- Data Packet, then checksum
//!                 | 03 ss type name )            -- Request
//! ss        := u7(00..=7E)                       -- the source, never the all-call
//! type      := u7{4}
//! name      := ( 20..=7E )*                      -- to the end of the message
//! ```

use winnow::Parser;
use winnow::combinator::{alt, fail, preceded};
use winnow::token::{any, literal, take_while};

use tutti_ump::{U7, U28};

use super::{
    FILE_NAME_MAX_BYTES, FILE_PACKET_MAX_BYTES, FileDataPacket, FileDump, FileHeader, FileName,
    FileRequest, FileType,
};
use crate::SysexDeviceId;
use crate::inline_list::InlineList;
use crate::universal::read::{Res, u7};

/// The source device id: any but the all-call.
fn source(input: &mut &[u8]) -> Res<SysexDeviceId> {
    any.verify_map(SysexDeviceId::new).parse_next(input)
}

fn file_type(input: &mut &[u8]) -> Res<FileType> {
    (u7, u7, u7, u7)
        .map(|(a, b, c, d)| FileType::new([a, b, c, d]))
        .parse_next(input)
}

/// The rest of the message as a name, printable and within the crate's bound.
fn name(input: &mut &[u8]) -> Res<FileName> {
    take_while(0..=FILE_NAME_MAX_BYTES, |byte: u8| {
        (0x20..=0x7E).contains(&byte)
    })
    .verify_map(|bytes: &[u8]| FileName::from_bytes(bytes).ok())
    .parse_next(input)
}

/// Four data bytes as a length, least significant first.
fn length(input: &mut &[u8]) -> Res<U28> {
    (u7, u7, u7, u7)
        .verify_map(|(a, b, c, d)| {
            U28::new(
                u32::from(a.get())
                    | u32::from(b.get()) << 7
                    | u32::from(c.get()) << 14
                    | u32::from(d.get()) << 21,
            )
        })
        .parse_next(input)
}

fn header(input: &mut &[u8]) -> Res<FileHeader> {
    let (source, file_type, length, name) = (source, file_type, length, name).parse_next(input)?;
    Ok(FileHeader {
        source,
        file_type,
        length,
        name,
    })
}

fn request(input: &mut &[u8]) -> Res<FileRequest> {
    let (source, file_type, name) = (source, file_type, name).parse_next(input)?;
    Ok(FileRequest {
        source,
        file_type,
        name,
    })
}

/// The stored bytes of `encoded`: each group of up to eight is a byte of sign bits (the first
/// file byte's in bit 6) and the low seven bits of up to seven bytes. A group of the sign byte
/// alone holds no byte and is no group.
fn decode(encoded: &[u8]) -> Option<InlineList<u8, FILE_PACKET_MAX_BYTES>> {
    let mut data = InlineList::new();
    for group in encoded.chunks(8) {
        let (&signs, low) = group.split_first()?;
        if low.is_empty() {
            return None;
        }
        for (place, &byte) in low.iter().enumerate() {
            let sign = (signs >> (6 - place)) & 1;
            data.push(sign << 7 | byte).then_some(())?;
        }
    }
    Some(data)
}

/// `kk cc`, the `cc + 1` encoded bytes, and the checksum that follows them.
fn packet(input: &mut &[u8]) -> Res<(FileDataPacket, U7)> {
    let (number, count) = (u7, u7).parse_next(input)?;
    let encoded = winnow::token::take(usize::from(count.get()) + 1).parse_next(input)?;
    let Some(data) = decode(encoded) else {
        return fail.parse_next(input);
    };
    let checksum = u7.parse_next(input)?;
    Ok((FileDataPacket { number, data }, checksum))
}

/// What a File Dump message read, and the checksum byte it carried if it has one to check.
pub(crate) fn parse(input: &mut &[u8]) -> Res<(FileDump, Option<U7>)> {
    preceded(
        literal(0x07_u8),
        alt((
            preceded(literal(0x01_u8), header).map(|header| (FileDump::Header(header), None)),
            preceded(literal(0x02_u8), packet)
                .map(|(packet, checksum)| (FileDump::Packet(packet), Some(checksum))),
            preceded(literal(0x03_u8), request).map(|request| (FileDump::Request(request), None)),
        )),
    )
    .parse_next(input)
}

/// Whether the sub-ID#2 of a File Dump payload (when one follows) is one [`parse`] reads.
pub(crate) fn reads(second: Option<u8>) -> bool {
    second.is_none_or(|sub| (0x01..=0x03).contains(&sub))
}
