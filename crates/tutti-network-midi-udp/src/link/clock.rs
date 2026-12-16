//! [`Clock`]: the link's one reading of time.

use std::time::Duration;
use tutti_ump::Instant;

/// The link's clock: the OS clock read through `web_time`, and the one place its instants become
/// the endpoint's [`Instant`]s and back. An endpoint's instant is the microseconds since `origin`,
/// taken when the link is made, so every instant the link hands out shares that one origin.
#[derive(Clone, Copy, Debug)]
pub(super) struct Clock {
    origin: web_time::Instant,
}

impl Clock {
    pub(super) fn new() -> Self {
        Self {
            origin: web_time::Instant::now(),
        }
    }

    /// The link's current instant; microseconds past `u64::MAX` saturate.
    pub(super) fn now(self) -> Instant {
        let micros = web_time::Instant::now()
            .saturating_duration_since(self.origin)
            .as_micros();
        Instant::from_micros(u64::try_from(micros).unwrap_or(u64::MAX))
    }

    /// The OS instant of an endpoint's `deadline`, or `None` where it is past what the OS clock
    /// has.
    pub(super) fn to_os(self, deadline: Instant) -> Option<web_time::Instant> {
        self.origin
            .checked_add(Duration::from_micros(deadline.as_micros()))
    }
}
