//! `DOMHighResTimeStamp`: milliseconds on `performance.now()`, and the times of this crate.

use std::time::Duration;

/// The time a `DOMHighResTimeStamp` of `ms` milliseconds is, or `None` where it is no time: 0, a
/// negative number, NaN or an infinity. The DOM says an event's `timeStamp` is when it was received
/// and does not promise one on every event, so what is no time is placed by when it was seen.
pub(super) fn stamp(ms: f64) -> Option<Duration> {
    // Longer than a `Duration` holds is no time either.
    (ms.is_finite() && ms > 0.0)
        .then(|| Duration::try_from_secs_f64(ms / 1000.0).ok())
        .flatten()
}

/// The time of a reading of `performance.now()`, `ms` milliseconds: zero where it is no time.
pub(super) fn reading(ms: f64) -> Duration {
    if ms.is_finite() && ms > 0.0 {
        Duration::try_from_secs_f64(ms / 1000.0).unwrap_or(Duration::ZERO)
    } else {
        Duration::ZERO
    }
}

/// The `DOMHighResTimeStamp` of a time on `performance.now()`, in milliseconds.
pub(super) fn timestamp(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests;
