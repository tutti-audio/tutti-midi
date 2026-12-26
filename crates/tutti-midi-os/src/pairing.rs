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
    os_time: Duration,
}

impl Pairing {
    /// The pairing of `program` and `os_time`, read at the same moment.
    pub(crate) const fn new(program: Instant, os_time: Duration) -> Self {
        Self { program, os_time }
    }

    /// The pairing of the reading `os_time` with the midpoint of `before` and `after`, the two
    /// readings of the client's clock the operating system's was read between: the reading's own
    /// delay is split between the two sides. Readings out of order pair at `before`.
    pub(crate) fn midpoint(before: Instant, after: Instant, os_time: Duration) -> Self {
        let half = after.saturating_duration_since(before) / 2;
        Self::new(before.checked_add(half).unwrap_or(before), os_time)
    }

    /// The pairing of the operating system's clock with the client's, read now: `now` reads the
    /// client's clock, and `read` the operating system's, between two of its readings.
    #[cfg_attr(
        not(any(target_os = "macos", test)),
        expect(dead_code, reason = "Core MIDI's host clock always answers")
    )]
    pub(crate) fn measure(now: impl Fn() -> Instant, read: impl FnOnce() -> Duration) -> Self {
        let before = now();
        let os_time = read();
        Self::midpoint(before, now(), os_time)
    }

    /// [`measure`](Self::measure) where the operating system's clock may refuse its reading, which
    /// is the error and ends the measure: the client's clock is read once.
    #[cfg_attr(
        all(target_os = "macos", not(test)),
        expect(dead_code, reason = "Core MIDI's host clock always answers")
    )]
    pub(crate) fn try_measure<E>(
        now: impl Fn() -> Instant,
        read: impl FnOnce() -> Result<Duration, E>,
    ) -> Result<Self, E> {
        let before = now();
        let os_time = read()?;
        Ok(Self::midpoint(before, now(), os_time))
    }

    /// The instant of an event stamped `stamp` on the operating system's clock: as long before
    /// the client's reading as `stamp` is before the operating system's. A stamp after the
    /// reading, or one that reaches before the client clock's origin, is the client's reading.
    pub(crate) fn arrival(self, stamp: Duration) -> Instant {
        self.program
            .checked_sub(self.os_time.saturating_sub(stamp))
            .unwrap_or(self.program)
    }

    /// The operating system clock's reading at `at`, the inverse of [`arrival`](Self::arrival):
    /// the pairing's reading plus as long as `at` is after the client's, less as long before,
    /// never below zero, and saturating at what a `Duration` holds.
    pub(crate) fn departure(self, at: Instant) -> Duration {
        match at.checked_duration_since(self.program) {
            Some(after) => self.os_time.saturating_add(after),
            None => self
                .os_time
                .saturating_sub(self.program.saturating_duration_since(at)),
        }
    }

    /// The operating system clock's reading in this pairing.
    pub(crate) const fn os_time(self) -> Duration {
        self.os_time
    }
}

/// The instants of the events of one input: a pairing kept while it is trusted.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Arrivals {
    /// The pairing, and the client's reading when it was taken.
    pairing: Option<(Pairing, Instant)>,
}

impl Arrivals {
    /// Whether the kept pairing must be read again at `now` for an event stamped `stamp`: there
    /// is none, the event came after it, or it is older than [`PAIRING_AGE`].
    fn is_stale(self, stamp: Duration, now: Instant) -> bool {
        self.pairing.is_none_or(|(pairing, read)| {
            stamp > pairing.os_time() || now.saturating_duration_since(read) > PAIRING_AGE
        })
    }

    /// The instant, at the reading `now`, of an event stamped `stamp` on the operating system's
    /// clock. A fresh pairing comes from `pair` when the kept one is stale: one reading of the
    /// operating system's clock, not one per event. With no pairing to be had the event is at
    /// `now`.
    ///
    /// The instant is never after `now`. It may be before the one given to the event ahead, when
    /// two pairings place events by readings of two clocks that were not taken at one instant: the
    /// input's sink brings it up to that one.
    pub(crate) fn arrival(
        &mut self,
        stamp: Duration,
        now: Instant,
        pair: impl FnOnce() -> Option<Pairing>,
    ) -> Instant {
        if self.is_stale(stamp, now) {
            self.pairing = pair().map(|pairing| (pairing, now));
        }
        self.pairing
            .map_or(now, |(pairing, _)| pairing.arrival(stamp))
            .min(now)
    }
}

#[cfg(test)]
mod tests;
