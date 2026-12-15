//! Pairing an operating system's clock with the client's: pure arithmetic over readings given to
//! it. Nothing here reads a clock.
//!
//! An operating system stamps an event on a clock of its own (an ALSA queue's real time since it
//! started, Core MIDI's host time). A backend reads that clock and the client's clock together
//! once, as a [`Pairing`]; an event's [`Instant`] is then as long before the client's reading as
//! its stamp is before the operating system's, and a send time becomes the operating system's
//! reading by the inverse.

use std::time::Duration;

use tutti_ump::Instant;

/// How long a pairing of an input is trusted: the two clocks run apart by parts per million, and
/// a pairing this old has drifted by microseconds at most.
pub(crate) const PAIRING_AGE: Duration = Duration::from_secs(1);

/// An operating system clock read together with the client's.
///
/// A pairing for output is read afresh for each batch and not kept for the life of an output,
/// because the two clocks do not keep step: one that stops across a sleep, or is slewed, would
/// carry a pairing further from the instants the client is given with every second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pairing {
    /// The client's reading.
    program: Instant,
    /// The operating system clock's reading, at the same moment.
    os: Duration,
}

impl Pairing {
    /// The pairing of `program` and `os`, read at the same moment.
    pub(crate) const fn new(program: Instant, os: Duration) -> Self {
        Self { program, os }
    }

    /// The pairing of the reading `os` with the midpoint of `before` and `after`, the two
    /// readings of the client's clock the operating system's was read between: the reading's own
    /// delay is split between the two sides. Readings out of order pair at `before`.
    pub(crate) fn midpoint(before: Instant, after: Instant, os: Duration) -> Self {
        let half = after.saturating_duration_since(before) / 2;
        Self::new(before.checked_add(half).unwrap_or(before), os)
    }

    /// The instant of an event stamped `stamp` on the operating system's clock: as long before
    /// the client's reading as `stamp` is before the operating system's. A stamp after the
    /// reading, or one that reaches before the client clock's origin, is the client's reading.
    pub(crate) fn arrival(self, stamp: Duration) -> Instant {
        self.program
            .checked_sub(self.os.saturating_sub(stamp))
            .unwrap_or(self.program)
    }

    /// The operating system clock's reading at `at`, the inverse of [`arrival`](Self::arrival):
    /// the pairing's reading plus as long as `at` is after the client's, less as long before,
    /// never below zero. `None` where the reading is past what a `Duration` holds.
    pub(crate) fn departure(self, at: Instant) -> Option<Duration> {
        match at.checked_duration_since(self.program) {
            Some(after) => self.os.checked_add(after),
            None => Some(
                self.os
                    .saturating_sub(self.program.saturating_duration_since(at)),
            ),
        }
    }

    /// The operating system clock's reading in this pairing.
    pub(crate) const fn os(self) -> Duration {
        self.os
    }
}

/// The instants of the events of one input: a pairing kept while it is trusted, and the order the
/// events arrived in.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Arrivals {
    /// The pairing, and the client's reading when it was taken.
    pairing: Option<(Pairing, Instant)>,
    /// The instant given to the event before: an input delivers its events in order, so none
    /// arrives before the one ahead of it.
    latest: Option<Instant>,
}

impl Arrivals {
    /// Whether the held pairing must be read again at `now` for an event stamped `stamp`: there
    /// is none, the event came after it, or it is older than [`PAIRING_AGE`].
    fn is_stale(self, stamp: Duration, now: Instant) -> bool {
        self.pairing.is_none_or(|(pairing, read)| {
            stamp > pairing.os() || now.saturating_duration_since(read) > PAIRING_AGE
        })
    }

    /// The instant, at the reading `now`, of an event stamped `stamp` on the operating system's
    /// clock. A fresh pairing comes from `pair` when the held one is stale: one reading of the
    /// operating system's clock, not one per event. With no pairing to be had the event is at
    /// `now`.
    ///
    /// The instant is never after `now`, and never before the one given to the event ahead.
    pub(crate) fn at(
        &mut self,
        stamp: Duration,
        now: Instant,
        pair: impl FnOnce() -> Option<Pairing>,
    ) -> Instant {
        if self.is_stale(stamp, now) {
            self.pairing = pair().map(|pairing| (pairing, now));
        }
        let placed = self
            .pairing
            .map_or(now, |(pairing, _)| pairing.arrival(stamp))
            .min(now);
        self.in_order(placed)
    }

    /// The instant of an event the operating system did not stamp: `now`, but never before the
    /// event ahead.
    pub(crate) fn unstamped(&mut self, now: Instant) -> Instant {
        self.in_order(now)
    }

    /// `placed`, or the instant of the event before it when that is later. Two pairings place
    /// events by readings of two clocks that were not taken at one instant, so an event read
    /// after a refresh can land before one placed by the pairing before it.
    fn in_order(&mut self, placed: Instant) -> Instant {
        let at = self.latest.map_or(placed, |latest| latest.max(placed));
        self.latest = Some(at);
        at
    }
}

#[cfg(test)]
mod tests;
