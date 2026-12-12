//! File Dump (M1 p.40 to 43; MIDI 1.0 Detailed Specification 4.2.1, "FILE DUMP"): Universal
//! Non-Real Time System Exclusive sub-ID#1 `07`, the header, the data packet and the request
//! of a file transmitted between two devices.
//!
//! [`read()`](fn@crate::read) turns each into
//! [`Universal::FileDump`](crate::Universal::FileDump) of a [`FileDump`], and
//! [`Addressed::payload`](crate::Addressed::payload) writes the bytes back. The header's
//! `<device ID>` is the message's destination ([`Addressed`](crate::Addressed)); the Header and
//! the Request also carry the device id of the source, `ss`, which is never the all-call
//! ("7F 'all-call' is NOT acceptable here"), so a [`SysexDeviceId`].
//!
//! # Data packets
//!
//! A [`FileDataPacket`] is `F0 7E <device ID> 07 02 <packet #> <byte count> <data> <chksm> F7`:
//! no source id, as the specification's layout and its "137 bytes maximum" (`F0`, six bytes,
//! 128 encoded data bytes, the checksum and `F7`) have it, though its common header lists
//! one. The packet holds the file's bytes as they are stored (1 to [`FILE_PACKET_MAX_BYTES`] of
//! them); the wire carries them "7-bit-ized": each group of seven stored bytes is sent as eight,
//! the sign bits first (`0ABCDEFG`) then the low seven bits of each byte, and a short last
//! group has its sign bits in the top bits of its first byte (`0ABC0000`). `<byte count>` is
//! the number of encoded bytes less one, so a packet is at most 128 encoded bytes. `<chksm>`
//! is the XOR of every byte after `F0` up to it: the reader checks it, and a packet whose
//! checksum does not hold is [`UniversalRead::BadChecksum`](crate::UniversalRead::BadChecksum);
//! the writer computes it. A byte count that does not match the bytes, or one that leaves a
//! sign byte with no byte after it, is [`UniversalRead::Malformed`](crate::UniversalRead::Malformed).
//!
//! # The handshake
//!
//! A transfer is answered with the generic handshaking flags of the Sample Dump Standard plus
//! End of File (`7B` to `7F`; "For handshaking messages, the same generic set originally
//! created for Sample Dump Standard - plus a new EOF message - are to be used"). They are the
//! sample dump module's [`Handshake`](crate::sample_dump::Handshake)s, since the bytes of one
//! cannot tell which dump they belong to: a receiver answers a Header with an ACK, Wait or
//! Cancel, a Data Packet with an ACK, NAK, Wait or Cancel, and the sender ends a transfer with
//! an EOF ([`HandshakeKind::EndOfFile`](crate::sample_dump::HandshakeKind::EndOfFile)), which
//! needs no response. The packet number of an ACK to a Header is undefined, and that of a
//! Wait, a Cancel and an EOF is ignored.

mod read;
mod write;

use tutti_ump::{U7, U28};

use crate::SysexDeviceId;
use crate::inline_list::InlineList;

pub(crate) use read::{parse, reads};

/// The most characters of a file name this crate holds. The specification gives a name "any
/// length" ("The filename may be any length, and may be omitted entirely"); this is the
/// crate's own bound.
pub const FILE_NAME_MAX_BYTES: usize = 128;

/// The most stored bytes of a data packet: 128 encoded bytes are sixteen groups of seven
/// ("this corresponds to sixteen groups of seven bytes, or 112 stored bytes").
pub const FILE_PACKET_MAX_BYTES: usize = 112;

/// The kind of file, four 7-bit ASCII bytes (`<type>`): a general description of it, of which
/// the specification recommends the associated constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileType([U7; 4]);

impl FileType {
    /// `MIDI`: a MIDI File.
    pub const MIDI: Self = Self::ascii(*b"MIDI");
    /// `MIEX`: a MIDIEX File.
    pub const MIDI_EX: Self = Self::ascii(*b"MIEX");
    /// `ESEQ`: an ESEQ File.
    pub const ESEQ: Self = Self::ascii(*b"ESEQ");
    /// `TEXT`: a 7-bit ASCII text file.
    pub const TEXT: Self = Self::ascii(*b"TEXT");
    /// `BIN `: a binary file (such as any MS-DOS file).
    pub const BINARY: Self = Self::ascii(*b"BIN ");
    /// `MAC `: a Macintosh file, sent as its MacBinary image.
    pub const MACINTOSH: Self = Self::ascii(*b"MAC ");

    const fn ascii(bytes: [u8; 4]) -> Self {
        Self([
            U7::masked(bytes[0]),
            U7::masked(bytes[1]),
            U7::masked(bytes[2]),
            U7::masked(bytes[3]),
        ])
    }

    /// The type of the four bytes, which a receiver recognises or not.
    #[must_use]
    pub const fn new(bytes: [U7; 4]) -> Self {
        Self(bytes)
    }

    /// The four bytes.
    #[must_use]
    pub const fn bytes(self) -> [U7; 4] {
        self.0
    }
}

/// Why a file name is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum FileNameError {
    /// A character outside printable ASCII, `20` to `7E`.
    #[error("a file name holds printable ASCII (20 to 7E) only")]
    NotPrintable,
    /// More than [`FILE_NAME_MAX_BYTES`] characters.
    #[error("a file name is at most {FILE_NAME_MAX_BYTES} characters")]
    TooLong,
}

/// A file name: printable ASCII (`20` to `7E`), "terminated by the message's F7". It may be
/// empty, which asks for or sends "whatever is currently loaded". Colons and backslashes may be
/// read as path separators by a receiver. The default is no name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FileName(InlineList<u8, FILE_NAME_MAX_BYTES>);

impl FileName {
    /// The name `text`.
    ///
    /// # Errors
    ///
    /// [`FileNameError::NotPrintable`] or [`FileNameError::TooLong`].
    pub fn new(text: &str) -> Result<Self, FileNameError> {
        Self::from_bytes(text.as_bytes())
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, FileNameError> {
        if !bytes.iter().all(|byte| (0x20..=0x7E).contains(byte)) {
            return Err(FileNameError::NotPrintable);
        }
        InlineList::from_slice(bytes)
            .map(Self)
            .ok_or(FileNameError::TooLong)
    }

    /// The characters.
    ///
    /// # Panics
    ///
    /// Never: the bytes are printable ASCII.
    #[must_use]
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(self.as_bytes()).expect("a file name is ASCII")
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }
}

/// A File Dump Header (`07 01`): the file about to be sent, from `source` to the message's
/// destination, the receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileHeader {
    /// The device id of the sender, `ss`.
    pub source: SysexDeviceId,
    /// What kind of file it is.
    pub file_type: FileType,
    /// The file's actual (un-encoded) length in bytes, four 7-bit bytes, least significant
    /// first. `0` means the length is not known, because the file is converted on the fly: the
    /// EOF then ends the transfer.
    pub length: U28,
    /// The file's name, if it has one.
    pub name: FileName,
}

/// A File Dump Request (`07 03`): `source` asks the message's destination, which becomes the
/// sender, for a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileRequest {
    /// The device id of the requester, `ss`, who becomes the receiver.
    pub source: SysexDeviceId,
    /// What kind of file is wanted.
    pub file_type: FileType,
    /// The file's name; none asks for whatever is currently loaded.
    pub name: FileName,
}

/// Why the bytes of a file are not a data packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum FileDataPacketError {
    /// No bytes: "one would never need to send zero bytes".
    #[error("a data packet holds at least one byte")]
    Empty,
    /// More than [`FILE_PACKET_MAX_BYTES`] bytes.
    #[error("a data packet holds at most {FILE_PACKET_MAX_BYTES} bytes")]
    TooLong,
}

/// A File Dump Data Packet (`07 02`): a run of the file's bytes and the packet's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileDataPacket {
    number: U7,
    data: InlineList<u8, FILE_PACKET_MAX_BYTES>,
}

impl FileDataPacket {
    /// The packet `number` (it "starts at 00 and increments with each new packet, resetting to
    /// 00 after it reaches 7FH") of the file's bytes `data`.
    ///
    /// # Errors
    ///
    /// [`FileDataPacketError::Empty`] or [`FileDataPacketError::TooLong`].
    pub fn new(number: U7, data: &[u8]) -> Result<Self, FileDataPacketError> {
        if data.is_empty() {
            return Err(FileDataPacketError::Empty);
        }
        InlineList::from_slice(data)
            .map(|data| Self { number, data })
            .ok_or(FileDataPacketError::TooLong)
    }

    /// The packet number.
    #[must_use]
    pub const fn number(&self) -> U7 {
        self.number
    }

    /// The file's bytes.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        self.data.as_slice()
    }
}

/// A File Dump message (Non-Real Time `07`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileDump {
    /// `01`: the file about to be sent.
    Header(FileHeader),
    /// `02`: a run of the file.
    Packet(FileDataPacket),
    /// `03`: a request for a file.
    Request(FileRequest),
}
