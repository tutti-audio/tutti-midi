//! The value of a UMP Stream identity that the spec leaves to the caller's policy: a random
//! Product Instance Id (the name cut for display is `tutti_ump::stream::Name::truncated`).

use tutti_ump::stream::ProductInstanceId;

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
/// use tutti_midi_state::random_instance_id;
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
