//! What the start of the service comes to, from what its thread has reported and the time.
//!
//! Starting Windows MIDI Services can wait for the Service Control Manager to start the service, in
//! a call that cannot be cancelled, so it runs on a thread of its own. This is the rule the client
//! follows while it waits for that thread: it is ready, it failed, or the bound
//! ([`Builder::start_timeout`](crate::Builder::start_timeout)) passed. Nothing in it reads a clock.

use std::time::Duration;

use crate::Error;

/// A start that began at an instant, and the bound it has.
#[derive(Clone, Copy, Debug)]
pub(super) struct Start {
    began: web_time::Instant,
    bound: Duration,
}

/// Where a start is.
#[derive(Debug)]
pub(super) enum Progress {
    /// The thread has not reported, and this much of the bound is left.
    Waiting(Duration),
    /// The thread reported that the service is started, within the bound.
    Ready,
    /// The thread reported a failure, within the bound.
    Failed(Error),
    /// The bound passed: before the thread reported, or while it was reporting.
    TimedOut,
}

impl Start {
    pub(super) const fn new(began: web_time::Instant, bound: Duration) -> Self {
        Self { began, bound }
    }

    /// Where the start is at `now`, given what its thread has reported: nothing yet (`None`), that
    /// it succeeded, or why it failed. A start that reports after the bound has timed out, whatever
    /// it reports: the client has ended by then.
    pub(super) fn progress(
        &self,
        now: web_time::Instant,
        reported: Option<&Result<(), Error>>,
    ) -> Progress {
        let waited = now.saturating_duration_since(self.began);
        if waited >= self.bound {
            return Progress::TimedOut;
        }
        match reported {
            None => Progress::Waiting(self.bound - waited),
            Some(Ok(())) => Progress::Ready,
            Some(Err(error)) => Progress::Failed(error.clone()),
        }
    }
}

#[cfg(test)]
mod tests;
