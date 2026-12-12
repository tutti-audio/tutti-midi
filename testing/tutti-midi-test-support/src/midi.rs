//! Builders for MIDI tests: one library call puts a `Voice1` or `Voice2` constructor at an
//! address with `Message::midi1` or `Message::midi2` and returns the [`Ump`]. A builder takes
//! a note as a bare `u8` where a test writes a literal, and panics on a number the field type
//! refuses.

use std::time::Duration;
use tutti_ump::stream::{DeviceIdentity, SoftwareRevision};
use tutti_ump::{Address, ManufacturerId, Message, NoteNumber, NoteVelocity, U7, Ump, Voice2};

/// A Device Identity whose manufacturer is the one-byte id `0x41` (M1 p.40's
/// Identity Reply), with family `01 02`, model `03 04` and revision `05 06 07 08`.
///
/// # Panics
///
/// Never: every byte is a constant below 128.
pub fn device_identity_one_byte_manufacturer() -> DeviceIdentity {
    DeviceIdentity {
        manufacturer: ManufacturerId::new(0x41).unwrap(),
        family: [U7::new(1).unwrap(), U7::new(2).unwrap()],
        model: [U7::new(3).unwrap(), U7::new(4).unwrap()],
        revision: SoftwareRevision::from([5, 6, 7, 8].map(|byte| U7::new(byte).unwrap())),
    }
}

/// `n` milliseconds.
pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A MIDI 2.0 Note On with no attribute.
///
/// # Panics
///
/// When `n` is above 127.
pub fn note_on(address: impl Into<Address>, n: u8, velocity: u16) -> Ump {
    Message::midi2(
        address,
        Voice2::note_on(NoteNumber::new(n).unwrap(), NoteVelocity::new(velocity)),
    )
    .into()
}

/// A MIDI 2.0 Note Off with no attribute.
///
/// # Panics
///
/// When `n` is above 127.
pub fn note_off(address: impl Into<Address>, n: u8, velocity: u16) -> Ump {
    Message::midi2(
        address,
        Voice2::note_off(NoteNumber::new(n).unwrap(), NoteVelocity::new(velocity)),
    )
    .into()
}
