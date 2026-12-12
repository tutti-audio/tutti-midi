//! The sans-IO timing vocabulary of the discoverers: a send that is repeated. Every
//! method takes the `now` it is asked at.

use std::time::Duration;

use web_time::Instant;

/// A request sent `attempts` times, the last of them ending its wait at `wait`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Retry {
    wait: Option<Instant>,
    attempts: u8,
}

impl Retry {
    /// A request sent for the first time at `now`, awaited for `timeout`.
    pub(crate) fn first(now: Instant, timeout: Duration) -> Self {
        Self {
            wait: now.checked_add(timeout),
            attempts: 1,
        }
    }

    /// Whether the last send's wait is over at `now`.
    pub(crate) fn due(self, now: Instant) -> bool {
        self.wait.is_some_and(|at| now >= at)
    }

    /// The instant the last send's wait ends.
    pub(crate) fn deadline(self) -> Option<Instant> {
        self.wait
    }

    /// Whether `max` sends are made.
    pub(crate) const fn spent(self, max: u8) -> bool {
        self.attempts >= max
    }

    /// The request is sent again at `now`, awaited for `timeout`.
    pub(crate) fn resend(&mut self, now: Instant, timeout: Duration) {
        self.wait = now.checked_add(timeout);
        self.attempts = self.attempts.saturating_add(1);
    }
}

#[cfg(test)]
mod tests;
