//! The values of a UMP Stream identity that the spec leaves to the caller's policy: a Stream
//! name cut for display and a random Product Instance Id.

use alloc::borrow::Cow;
use alloc::string::String;
use tutti_ump::stream::{Name, ProductInstanceId};
use unicode_normalization::{UnicodeNormalization, is_nfc};

/// The name for display: `text` composed to NFC, and cut at the last character boundary
/// within `N` bytes when it is longer. The cut is lossy text for a reader to show, never an
/// identity: two longer names that share a prefix share this name. A name a user typed or a
/// peer sent goes through [`Name::new`], which refuses a longer one.
///
/// `None` for a leading Byte Order Mark or a NUL, which no name holds; never for length.
///
/// ```
/// use tutti_midi_protocol::name_truncated;
/// use tutti_ump::stream::BlockName;
///
/// let name: BlockName = name_truncated(&"a".repeat(200)).unwrap();
/// assert_eq!(name.as_str(), "a".repeat(91));
/// ```
#[must_use]
pub fn name_truncated<const N: usize>(text: &str) -> Option<Name<N>> {
    let composed: Cow<'_, str> = if is_nfc(text) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfc().collect::<String>())
    };
    let mut end = composed.len().min(N);
    while !composed.is_char_boundary(end) {
        end -= 1;
    }
    // A NUL or a Byte Order Mark in the part that is cut away still refuses the whole text.
    if composed.contains('\0') || composed.starts_with('\u{FEFF}') {
        return None;
    }
    Name::new(&composed[..end])
}

/// A Product Instance Id for a Device that has no serial number to give (M2-104 §7.1.5 "should
/// declare a Product Instance Id"): the 128 `random` bits (from an OS random source) as 32
/// lowercase hex digits, so it is unique per Manufacturer, Family and Model for every
/// practical purpose.
///
/// The Id re-identifies a Device after power cycling only if the Device keeps it: the owner
/// stores the Id and declares the stored one next time, making one only when there is none
/// stored.
///
/// # Panics
///
/// Never: 32 hex digits are printable ASCII within the Id's bound.
///
/// ```
/// use tutti_midi_protocol::random_instance_id;
///
/// assert_eq!(random_instance_id([0xAB; 16]).as_str(), "ab".repeat(16));
/// ```
#[must_use]
pub fn random_instance_id(random: [u8; 16]) -> ProductInstanceId {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut digits = [0u8; 32];
    for (pair, byte) in digits.as_chunks_mut::<2>().0.iter_mut().zip(random) {
        *pair = [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 0xF)]];
    }
    ProductInstanceId::from_bytes(&digits)
        .expect("32 hex digits are printable ASCII within the bound")
}
