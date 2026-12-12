//! The writer: the reader's inverse, a fold of pure functions.
//!
//! [`measure`] is the length of the file [`write()`] produces and what its
//! length fields hold, run when a file is built; [`write()`] is then
//! infallible. An event is a pure function to its bytes ([`encode`]); a track
//! body is a fold of events over the running status ([`Running`]), which
//! elides a channel status byte equal to the one before it (SMF 1.0 section 3:
//! running status; sysex and meta cancel it); a chunk's length is computed from
//! the body it frames ([`chunk`]), never patched in afterwards. [`measure`]
//! runs the same encoding and the same fold as [`write()`] and keeps only the
//! lengths.

use tutti_ump::midi1::Midi1Bytes;

use super::SmfDivision;
use crate::TracksError;
use crate::file::with_extra;
use crate::file::{Lead, Meta, SmfEvent, SmfFormat, SysEx, Tick, Track};

/// The widest value a variable-length quantity holds: 28 bits.
const VLQ_MAX: u64 = 0x0FFF_FFFF;

/// The variable-length quantity of `n`: seven bits a byte, most significant
/// first, the top bit set on all but the last. Only the low 28 bits are
/// written: [`measure`] and the constructor's checks have refused a wider
/// value.
fn vlq(n: u64) -> impl Iterator<Item = u8> {
    let n = n & VLQ_MAX;
    (1..4u32)
        .rev()
        .filter(move |i| n >> (7 * i) != 0)
        .chain(std::iter::once(0))
        .map(move |i| (n >> (7 * i)) as u8 & 0x7F | if i > 0 { 0x80 } else { 0 })
}

/// An event's bytes, status byte first.
enum Encoded {
    /// A channel message: the only kind running status applies to.
    Channel(Midi1Bytes),
    /// Sysex, escape or meta: its bytes, and how many of them are the data its
    /// length counts.
    Other { bytes: Vec<u8>, data_len: usize },
}

impl Encoded {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Channel(b) => b.as_slice(),
            Self::Other { bytes, .. } => bytes,
        }
    }

    /// `TooLarge` if the length of the data does not fit the vlq that counts
    /// it.
    fn check(&self) -> Result<(), TracksError> {
        match self {
            Self::Other { data_len, .. } if *data_len as u64 > VLQ_MAX => {
                Err(TracksError::TooLarge)
            }
            _ => Ok(()),
        }
    }
}

/// `lead`, the length of `data` as a vlq, then `data`.
fn counted(lead: &[u8], data: &[u8]) -> Encoded {
    Encoded::Other {
        bytes: lead
            .iter()
            .copied()
            .chain(vlq(data.len() as u64))
            .chain(data.iter().copied())
            .collect(),
        data_len: data.len(),
    }
}

/// The running status (SMF 1.0 section 3): the status byte of the channel
/// message just written, which another channel message of the same status
/// leaves out. Any other event cancels it.
#[derive(Clone, Copy, Default)]
struct Running(Option<u8>);

impl Running {
    /// The bytes of `encoded` the file holds after this status, and the status
    /// after them.
    fn emit<'a>(&mut self, encoded: &'a Encoded) -> &'a [u8] {
        let bytes = encoded.bytes();
        let status = bytes
            .first()
            .copied()
            .filter(|_| matches!(encoded, Encoded::Channel(_)));
        let elided = usize::from(status.is_some() && status == self.0);
        self.0 = status;
        &bytes[elided..]
    }
}

/// A meta event's type byte and data.
fn meta_parts(meta: &Meta) -> (u8, Vec<u8>) {
    match meta {
        Meta::Text { kind, bytes } => (kind.meta_type(), bytes.to_vec()),
        Meta::Tempo {
            micros_per_quarter,
            extra,
        } => (0x51, with_extra(&micros_per_quarter.to_wire(), extra)),
        Meta::TimeSignature {
            numerator,
            denominator_power,
            clocks_per_click,
            thirty_seconds_per_quarter,
            extra,
        } => (
            0x58,
            with_extra(
                &[
                    *numerator,
                    *denominator_power,
                    *clocks_per_click,
                    *thirty_seconds_per_quarter,
                ],
                extra,
            ),
        ),
        Meta::KeySignature {
            sharps,
            minor,
            extra,
        } => (
            0x59,
            with_extra(&[sharps.cast_unsigned(), u8::from(*minor)], extra),
        ),
        Meta::ChannelPrefix { channel, extra } => (0x20, with_extra(&[channel.get()], extra)),
        Meta::SequencerSpecific { manufacturer, data } => {
            let id = manufacturer.sysex_bytes().map(tutti_ump::U7::get);
            let id_len = if manufacturer.is_extended() { 3 } else { 1 };
            (0x7F, with_extra(&id[..id_len], data))
        }
        Meta::Other { kind, data } => (kind.get(), data.to_vec()),
        Meta::Malformed(malformed) => (malformed.kind(), malformed.data().to_vec()),
    }
}

/// One event as bytes.
fn encode(event: &SmfEvent) -> Encoded {
    match event {
        SmfEvent::Channel { channel, message } => Encoded::Channel(message.bytes(*channel)),
        SmfEvent::SysEx(SysEx::Complete(data)) => counted(
            &[0xF0],
            &data
                .iter()
                .map(|b| b.get())
                .chain([0xF7])
                .collect::<Vec<u8>>(),
        ),
        SmfEvent::SysEx(SysEx::Start(data)) => {
            counted(&[0xF0], &data.iter().map(|b| b.get()).collect::<Vec<u8>>())
        }
        SmfEvent::Escape(data) => counted(&[0xF7], data),
        SmfEvent::Meta(meta) => {
            let (kind, data) = meta_parts(meta);
            counted(&[0xFF, kind], &data)
        }
    }
}

/// A track body's fold state: the bytes so far, the running status, and the
/// tick of the last event.
type Fold = (Vec<u8>, Running, Tick);

/// The delta from `from` to `to` as vlq bytes.
fn delta(from: Tick, to: Tick) -> impl Iterator<Item = u8> {
    vlq(to.0.saturating_sub(from.0))
}

/// A lead as the meta event at delta 0 that it is.
fn lead_event(lead: &Lead) -> Encoded {
    let (kind, data) = lead.wire();
    counted(&[0xFF, kind], &data)
}

/// Folds one event onto the body: its delta, then its bytes without a status
/// byte the running status already holds.
fn append((mut out, mut running, at): Fold, (tick, event): &(Tick, SmfEvent)) -> Fold {
    let encoded = encode(event);
    out.extend(delta(at, *tick));
    out.extend(running.emit(&encoded));
    (out, running, *tick)
}

/// A track body's opening: each lead after a delta of 0. Each is a meta event,
/// so no running status survives it.
fn opening(leads: &[Lead]) -> Vec<u8> {
    leads
        .iter()
        .flat_map(|lead| std::iter::once(0).chain(lead_event(lead).bytes().to_vec()))
        .collect()
}

/// A track's body: its events, then End of Track at its `end`.
fn body(track: &Track, leads: &[Lead]) -> Vec<u8> {
    let (out, _, at) = track
        .events()
        .iter()
        .fold((opening(leads), Running::default(), Tick(0)), append);
    out.into_iter()
        .chain(delta(at, track.end()))
        .chain(END_OF_TRACK)
        .collect()
}

/// `FF 2F 00`, after its delta.
const END_OF_TRACK: [u8; 3] = [0xFF, 0x2F, 0x00];

/// A chunk: its type, the length of `body`, the body. [`measure`] has checked
/// that the length fits.
fn chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len()).unwrap_or(u32::MAX);
    kind.iter()
        .copied()
        .chain(len.to_be_bytes())
        .chain(body.iter().copied())
        .collect()
}

/// The length of the SMF [`write()`] makes of `tracks`, checked against the
/// format's length fields: every event's data is at most 28 bits long, and
/// every track chunk is at most 32 bits long.
///
/// It runs [`write()`]'s encoding and running-status fold event by event and
/// keeps only the lengths, so a size rule is written once. It allocates the
/// bytes of one event at a time (a sysex, escape or meta event's, and a
/// lead's), none for a channel message, and never a track body.
///
/// # Errors
///
/// [`TracksError::TooLarge`] for an event or a chunk past its length field. A
/// caller has checked the rest ([`StandardMidiFile`](crate::StandardMidiFile)'s constructor):
/// events in order, a delta that fits the wire's 28 bits, only group-0 MIDI
/// 1.0 messages, at most 65535 tracks.
pub(crate) fn measure(tracks: &[Track], leads: &[Vec<Lead>]) -> Result<u64, TracksError> {
    let mut file = (HEADER_CHUNK_LEN + CHUNK_FRAME_LEN) as u64;
    for (track, track_leads) in tracks.iter().zip(leads) {
        let (mut at, mut running) = (Tick(0), Running::default());
        let mut total = 0u64;
        for lead in track_leads {
            let encoded = lead_event(lead);
            encoded.check()?;
            // The delta of 0, then the event.
            total += 1 + encoded.bytes().len() as u64;
        }
        for (tick, event) in track.events() {
            let encoded = encode(event);
            encoded.check()?;
            total += (delta(at, *tick).count() + running.emit(&encoded).len()) as u64;
            at = *tick;
        }
        total += (delta(at, track.end()).count() + END_OF_TRACK.len()) as u64;
        if total > u64::from(u32::MAX) {
            return Err(TracksError::TooLarge);
        }
        file += CHUNK_FRAME_LEN as u64 + total;
    }
    Ok(file)
}

/// The bytes of a chunk's type and length.
const CHUNK_FRAME_LEN: usize = 8;

/// The bytes of the header chunk's body: format, track count and division.
const HEADER_CHUNK_LEN: usize = 6;

/// Writes `tracks` as an SMF of `format` and `division`.
///
/// Each track ends with an End of Track at its `end`. A caller has checked the
/// tracks with [`measure`] and the constructor's rules.
pub(crate) fn write(
    format: SmfFormat,
    division: SmfDivision,
    tracks: &[Track],
    leads: &[Vec<Lead>],
) -> Vec<u8> {
    let count = u16::try_from(tracks.len()).unwrap_or(u16::MAX);
    let header: Vec<u8> = [format.word(), count, division.word()]
        .into_iter()
        .flat_map(u16::to_be_bytes)
        .collect();
    std::iter::once(chunk(b"MThd", &header))
        .chain(
            tracks
                .iter()
                .zip(leads)
                .map(|(t, l)| chunk(b"MTrk", &body(t, l))),
        )
        .collect::<Vec<_>>()
        .concat()
}

#[cfg(test)]
mod tests;
