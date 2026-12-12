//! The Timeout Wait ACK (M2-101 §5.10, Table 14): how long it asks, and how a
//! transaction's deadline takes it.

use std::time::Duration;
use tutti_units::Unit;
use web_time::Instant;

use super::{AckStatus, StatusMessage};

/// How long an Initiator waits on a peer's answer where the specification gives
/// no limit: 3 seconds. A Profile Inquiry, Set Profile On or Off, or Details
/// Inquiry waits this long for its answer; a Process Inquiry Capabilities for
/// its reply; and a MIDI Message Report for its Reply and then for its End.
///
/// The figure is this crate's choice. M2-101 gives no wait for Profile Configuration
/// or Process Inquiry; the waits it does state are kept apart:
/// [`DISCOVERY_WINDOW`](crate::DISCOVERY_WINDOW) (§5.5.5, at least 3 seconds)
/// and [`PE_TIMEOUT`](crate::PE_TIMEOUT) (M2-103 §12.2, under 3 seconds).
pub const PEER_REPLY_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a Timeout Wait asks to keep a transaction open: 0 to 127 tenths of
/// a second, 0 to 12.7 s (M2-101 Table 14, M2-103 §12.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Unit)]
#[unit(range(
    what = "a timeout wait (0 to 127 tenths of a second)",
    valid = |raw| raw <= 127
))]
pub struct TimeoutWait(u8);

impl TimeoutWait {
    /// The wait in tenths of a second.
    #[must_use]
    pub const fn tenths(self) -> u8 {
        self.get()
    }

    /// The wait.
    #[must_use]
    pub const fn duration(self) -> Duration {
        Duration::from_millis(self.get() as u64 * 100)
    }

    /// The wait a Timeout Wait ACK asks (Status Code `0x10`, Status Data in
    /// tenths of a second), or `None` for any other ACK.
    #[must_use]
    pub fn from_ack(ack: &StatusMessage<AckStatus>) -> Option<Self> {
        match ack.status {
            AckStatus::TimeoutWait(wait) => Some(wait),
            _ => None,
        }
    }

    /// Adds this wait to a transaction's deadline (M2-103 §12.2.1: the wait is
    /// added to the current timeout period).
    ///
    /// A deadline that never passes (`None`) stays so, and so does one pushed past
    /// what the clock represents.
    pub(crate) fn extend(self, wait: &mut Option<Instant>) {
        *wait = wait.and_then(|at| at.checked_add(self.duration()));
    }
}

/// The deadline `timeout` after `now`; one the clock cannot represent never passes
/// (`None`).
pub(crate) fn deadline_after(now: Instant, timeout: Duration) -> Option<Instant> {
    now.checked_add(timeout)
}

/// Whether a deadline's time is up at `now`: at the deadline itself, and after. A
/// deadline that never passes (`None`) is never up.
pub(crate) fn deadline_passed(deadline: Option<Instant>, now: Instant) -> bool {
    deadline.is_some_and(|at| now >= at)
}

/// The earlier of two deadlines, a wait bounded by both; `None` never passes, so it
/// bounds nothing.
pub(crate) fn sooner(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests;
