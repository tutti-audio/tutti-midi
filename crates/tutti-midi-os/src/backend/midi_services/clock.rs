//! The service's clock paired with the client's.

use tutti_midi_services::{Session, TimestampFrequency};
use tutti_ump::Instant;

use crate::pairing::{Departures, Pairing};

/// The service's clock read between two readings of the client's.
///
/// `None` where the service will not give its time.
pub(super) fn pair(
    now: impl Fn() -> Instant,
    session: &Session,
    frequency: TimestampFrequency,
) -> Option<Pairing> {
    Pairing::try_measure(now, || {
        let ticks = session.now().map_err(|_| ())?;
        Ok::<_, ()>(frequency.to_duration(ticks))
    })
    .ok()
}

/// The ticks of the service's clock at which `at` falls, by `departures` and the `pairing` read now:
/// the fewest that last at least until then. `None` where the time is past what the clock counts.
pub(super) fn ticks_at(
    frequency: TimestampFrequency,
    departures: &mut Departures,
    pairing: Pairing,
    at: Instant,
) -> Option<u64> {
    frequency.to_ticks(departures.departure(at, pairing))
}

#[cfg(test)]
mod tests;
