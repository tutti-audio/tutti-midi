//! When to try the creation of the process's client again while the MIDI server is not up.
//!
//! Core MIDI starts its server on demand and the server exits when idle. A client created while it
//! is exiting fails with status -304 (the status `MIDIClientCreate` returns when its connection to
//! the server fails; `MIDIServices.h` names no constant for it), and a fresh server is up about five
//! seconds later. [`Backoff`] is the schedule of the attempts: a pure function of the `now` it is
//! given, with no clock and no sleep.

use std::time::Duration;

use web_time::Instant;

/// The status of a client creation that failed because the server was gone.
pub(super) const SERVER_GONE: i32 = -304;

/// The first wait between attempts, which doubles up to [`LONGEST_WAIT`].
const FIRST_WAIT: Duration = Duration::from_millis(100);

/// The longest wait between attempts.
const LONGEST_WAIT: Duration = Duration::from_secs(1);

/// What a poll at some instant does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// The next attempt is not due yet.
    Wait,
    /// An attempt is due now.
    Attempt,
    /// The bound has passed: no attempt is made.
    TimedOut,
}

/// What to do after an attempt that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AfterFailure {
    /// Try again at [`Backoff::deadline`].
    Retry,
    /// Give the error.
    Fail,
}

/// The waits between attempts to create the client: 100 ms, doubling to one second, until the bound
/// from the first attempt. An attempt is made only at an instant before the bound, and the last wait
/// is cut to it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Backoff {
    wait: Duration,
    bound_at: Instant,
    next_at: Instant,
    single_attempt: bool,
}

impl Backoff {
    /// The schedule for a first attempt at `start` that keeps trying for `bound`.
    ///
    /// `last_timeout` is the instant an earlier creation's window ended in failure. Within `bound` of it
    /// the server is still known to be gone, so this creation makes its one attempt and does not
    /// retry; after that it has a full window again.
    pub(super) fn new(start: Instant, bound: Duration, last_timeout: Option<Instant>) -> Self {
        Self {
            wait: FIRST_WAIT,
            bound_at: start + bound,
            next_at: start,
            single_attempt: last_timeout.is_some_and(|at| start < at + bound),
        }
    }

    /// When the next poll can make progress: the next attempt's instant, never past the bound.
    pub(super) fn deadline(&self) -> Instant {
        self.next_at
    }

    /// What a poll at `now` does.
    pub(super) fn step(&self, now: Instant) -> Step {
        if now >= self.bound_at {
            Step::TimedOut
        } else if now >= self.next_at {
            Step::Attempt
        } else {
            Step::Wait
        }
    }

    /// Whether a window that ran out should be remembered: it made more than one attempt.
    pub(super) fn made_a_window(&self) -> bool {
        !self.single_attempt
    }

    /// What to do after an attempt at `now` that failed with `status`: only a gone server is retried,
    /// with the next attempt a wait after `now` (the wait doubles up to the longest), cut to the
    /// bound.
    pub(super) fn failed(&mut self, status: Option<i32>, now: Instant) -> AfterFailure {
        if self.single_attempt || status != Some(SERVER_GONE) {
            return AfterFailure::Fail;
        }
        self.next_at = (now + self.wait).min(self.bound_at);
        self.wait = (self.wait * 2).min(LONGEST_WAIT);
        AfterFailure::Retry
    }
}

#[cfg(test)]
mod tests;
