//! The cap a host puts on one System Exclusive 7 message.

/// The longest SysEx7 payload (the bytes between `0xF0` and `0xF7`) a host passes a
/// `Sysex7Assembler` as its `max_message` less the two delimiters: 64 KiB. It is this crate's
/// cap on one message, not a limit the spec sets (M2-104 §7.7 states no maximum); an assembler
/// drops and counts a message past its `max_message`.
pub const SYSEX7_MAX_PAYLOAD: usize = 64 * 1024;
