//! How long the driver may hold a System Exclusive message.

use std::time::Duration;

use tutti_ump::midi1::data_format::wire_duration;

/// What a send may take beyond what its bytes take on a MIDI 1.0 wire: a driver that is slower
/// than the wire by this much has stopped answering.
const SLACK: Duration = Duration::from_secs(1);

/// How long the driver may take to return a System Exclusive message of `bytes` bytes, framing
/// included, after `midiOutLongMsg`: what the bytes take on a MIDI 1.0 wire
/// ([`wire_duration`]), plus [`SLACK`].
pub(super) fn sysex_timeout(bytes: usize) -> Duration {
    wire_duration(bytes).saturating_add(SLACK)
}

#[cfg(test)]
mod tests;
