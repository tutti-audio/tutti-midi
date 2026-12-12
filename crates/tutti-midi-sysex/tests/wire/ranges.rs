//! The Universal System Exclusive ids are M1's.

use tutti_midi_sysex::{IDENTITY_REQUEST, UNIVERSAL_NON_REAL_TIME, UNIVERSAL_REAL_TIME};
use tutti_ump::sysex::Sysex7Message;

/// M1 p.34: the Universal System Exclusive ids are `7E` (Non-Real Time) and `7F`
/// (Real Time), and M1 p.40's Identity Request to every device is
/// `F0 7E 7F 06 01 F7`.
#[test]
fn the_universal_ids_and_the_identity_request_are_m1s() {
    assert_eq!(UNIVERSAL_NON_REAL_TIME, 0x7E);
    assert_eq!(UNIVERSAL_REAL_TIME, 0x7F);
    let framed = [0xF0, 0x7E, 0x7F, 0x06, 0x01, 0xF7];
    let request = Sysex7Message::try_from(&framed[..]).unwrap();
    assert_eq!(request.payload().bytes(), IDENTITY_REQUEST);
}
