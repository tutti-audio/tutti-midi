//! UMP into the bytes of a Web MIDI `send`.

use tutti_ump::midi1::data_format::system_exclusive;

use crate::midi1::Wire;

/// Appends to `out` the bytes `wire` is on a MIDI 1.0 wire, and returns whether it was anything.
///
/// A channel or System message is its status byte and its data bytes: Web MIDI's `send` takes no
/// running status, so every message carries its status. A System Exclusive message is its payload
/// between `F0` and `F7`. [`Wire::Nothing`] adds nothing.
pub(super) fn append(wire: Wire<'_>, out: &mut Vec<u8>) -> bool {
    match wire {
        Wire::Voice(channel, message) => {
            out.extend_from_slice(message.to_bytes(channel).as_slice())
        }
        Wire::System(message) => out.extend_from_slice(message.to_bytes().as_slice()),
        Wire::SysEx(payload) => out.extend(system_exclusive(payload.bytes())),
        Wire::Nothing => return false,
    }
    true
}

#[cfg(test)]
mod tests;
