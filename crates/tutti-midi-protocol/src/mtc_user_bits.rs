//! The MTC User Bits message (MIDI Time Code specification, "User Bits"): Universal Real Time
//! System Exclusive `7F <device ID> 01 02 u1 u2 u3 u4 u5 u6 u7 u8 u9`, the 32 user bits of a
//! SMPTE time code and its two binary group flag bits.
//!
//! [`read()`](fn@crate::read) turns it into [`Universal::MtcUserBits`](crate::Universal::MtcUserBits)
//! of an [`MtcUserBits`], and [`Addressed::payload`](crate::Addressed::payload) writes the bytes
//! back. The specification addresses it to `7F`, "message intended for entire system"; the
//! header's recipient is the destination as in every Universal message. `u1` to `u8` are the
//! SMPTE/EBU Binary Groups 1 to 8, each `0000xxxx`, and `u9` is `000000ji`: a byte with a
//! bit above those is [`UniversalRead::Malformed`](crate::UniversalRead::Malformed).

use winnow::Parser;
use winnow::combinator::preceded;
use winnow::token::{any, literal};

use tutti_ump::{U4, U7};

use crate::universal::read::Res;
use crate::universal::write::UniversalPayload;

/// The SMPTE user bits: the eight Binary Groups and the two Binary Group Flag Bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MtcUserBits {
    /// Binary Groups 1 to 8 (`u1` to `u8`), `aaaa` to `hhhh`, in that order.
    pub groups: [U4; 8],
    /// Binary Group Flag 1, `j`: SMPTE time code bit 59 (EBU bit 43).
    pub flag_1: bool,
    /// Binary Group Flag 0, `i`: SMPTE time code bit 43 (EBU bit 27).
    pub flag_0: bool,
}

impl MtcUserBits {
    /// The user bits that carry the four 8-bit `characters`, with both flags clear. The nibbles
    /// "should be reassembled as four 8-bit characters in the order: hhhhgggg ffffeeee dddd
    /// cccc bbbbaaaa", so the first character's high nibble is Group 8 and the last
    /// character's low nibble Group 1.
    #[must_use]
    pub fn from_characters(characters: [u8; 4]) -> Self {
        let nibble = |group: usize| {
            let character = characters[3 - group / 2];
            U4::masked(if group.is_multiple_of(2) {
                character
            } else {
                character >> 4
            })
        };
        Self {
            groups: core::array::from_fn(nibble),
            flag_1: false,
            flag_0: false,
        }
    }

    /// The four 8-bit characters the groups carry, in the order of
    /// [`from_characters`](Self::from_characters).
    #[must_use]
    pub fn characters(&self) -> [u8; 4] {
        core::array::from_fn(|place| {
            let (high, low) = (7 - 2 * place, 6 - 2 * place);
            self.groups[high].get() << 4 | self.groups[low].get()
        })
    }
}

/// `01 02 u1 .. u8 u9`.
pub(crate) fn parse(input: &mut &[u8]) -> Res<MtcUserBits> {
    let nibble = || any.verify_map(U4::new);
    preceded(
        (literal(0x01_u8), literal(0x02_u8)),
        (
            (
                nibble(),
                nibble(),
                nibble(),
                nibble(),
                nibble(),
                nibble(),
                nibble(),
                nibble(),
            ),
            any.verify(|&flags: &u8| flags <= 0b11),
        ),
    )
    .map(|((a, b, c, d, e, f, g, h), flags)| MtcUserBits {
        groups: [a, b, c, d, e, f, g, h],
        flag_1: flags & 0b10 != 0,
        flag_0: flags & 0b01 != 0,
    })
    .parse_next(input)
}

impl UniversalPayload {
    /// `01 02 u1 .. u8 u9`.
    pub(crate) fn put_mtc_user_bits(&mut self, bits: &MtcUserBits) {
        self.put_all([0x01, 0x02]);
        self.put_u7s(bits.groups.map(|group| U7::masked(group.get())));
        self.put_u7(U7::masked(
            u8::from(bits.flag_1) << 1 | u8::from(bits.flag_0),
        ));
    }
}
