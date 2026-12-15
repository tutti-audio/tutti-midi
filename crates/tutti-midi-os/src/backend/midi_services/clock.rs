//! The service's clock paired with the client's.

use std::time::Duration;

use tutti_midi_services::{Session, TimestampFrequency};
use tutti_ump::Instant;

use crate::pairing::Pairing;
use crate::time::Clock;

/// The service's clock read between two readings of the client's.
///
/// `None` where the service will not give its time, or gives one a `Duration` cannot hold.
pub(super) fn pair(
    clock: Clock,
    session: &Session,
    frequency: TimestampFrequency,
) -> Option<Pairing> {
    let before = clock.now();
    let ticks = session.now().ok()?;
    let after = clock.now();
    Some(Pairing::midpoint(
        before,
        after,
        since_origin(frequency, ticks)?,
    ))
}

/// The time `ticks` of the service's clock last, as a `Duration` since its origin.
pub(super) fn since_origin(frequency: TimestampFrequency, ticks: u64) -> Option<Duration> {
    let nanos = frequency.to_nanos(ticks)?;
    Some(Duration::from_nanos(u64::try_from(nanos).ok()?))
}

/// The ticks of the service's clock at which `at` falls, by `pairing`: the fewest that last at
/// least until then. `None` where the time is past what the clock counts.
pub(super) fn ticks_at(
    frequency: TimestampFrequency,
    pairing: Pairing,
    at: Instant,
) -> Option<u64> {
    let departure = pairing.departure(at);
    frequency.to_ticks(i64::try_from(departure.as_nanos()).ok()?)
}

#[cfg(test)]
mod tests;
