//! How long the driver may hold a System Exclusive message.

use std::time::Duration;

/// What a send may take beyond what its bytes take on a MIDI 1.0 wire: a driver that is slower
/// than the wire by this much has stopped answering.
const SLACK: Duration = Duration::from_secs(1);

/// How long the driver may take to return a System Exclusive message of `bytes` bytes, framing
/// included, after `midiOutLongMsg`: 320 microseconds a byte on a MIDI 1.0 wire (31.25 kbaud, MIDI
/// 1.0 Detailed Specification, Hardware; a start bit, eight data bits and a stop bit make ten bits to a
/// byte), counted as a millisecond for every three bytes and one more, plus [`SLACK`].
pub(super) fn sysex_timeout(bytes: usize) -> Duration {
    let millis = u64::try_from(bytes / 3 + 1).unwrap_or(u64::MAX);
    Duration::from_millis(millis).saturating_add(SLACK)
}

#[cfg(test)]
mod tests;
