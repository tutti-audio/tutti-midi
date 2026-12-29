//! Pairing an operating system's clock with the client's: pure arithmetic over readings given to
//! it. Nothing here reads a clock.
//!
//! An operating system stamps an event on a clock of its own (an ALSA queue's real time since it
//! started, Core MIDI's host time, the time since a WinMM port started). A [`Pairing`] is that
//! clock and the client's read at one moment, and every backend places an event by it: as far from
//! the client's reading as its stamp is from the operating system's, never after the moment it was
//! seen, and at that moment where it has no stamp. A send time becomes the operating system's
//! reading by the inverse. [`Arrivals`] keeps a pairing of a clock that can be read, and
//! [`Departures`] one for what is sent; `PortStart` keeps one of a clock that only says how long a
//! port has run.

use std::time::Duration;

use tutti_ump::Instant;

/// How long a pairing of an input is trusted: the two clocks run apart by parts per million, and
/// a pairing this old has drifted by microseconds at most.
pub(crate) const PAIRING_AGE: Duration = Duration::from_secs(1);

/// How far apart the two clocks may run before what is sent is placed by a new pairing. Larger than
/// the error of reading them, and a third of the time one byte of MIDI takes on a cable.
const MAX_DRIFT: Duration = Duration::from_micros(100);

/// An operating system clock read together with the client's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pairing {
    /// The client's reading.
    program: Instant,
    /// The operating system clock's reading, at the same moment.
    os_time: Duration,
    /// How far from that moment the client's reading may be.
    uncertainty: Duration,
}

impl Pairing {
    /// The pairing of `program` and `os_time`, read at the same moment.
    pub(crate) const fn new(program: Instant, os_time: Duration) -> Self {
        Self {
            program,
            os_time,
            uncertainty: Duration::ZERO,
        }
    }

    /// The pairing of the reading `os_time` with the midpoint of `before` and `after`, the two
    /// readings of the client's clock the operating system's was read between: the reading's own
    /// delay is split between the two sides. Readings out of order pair at `before`.
    pub(crate) fn midpoint(before: Instant, after: Instant, os_time: Duration) -> Self {
        let half = after.saturating_duration_since(before) / 2;
        Self {
            uncertainty: half,
            ..Self::new(before.checked_add(half).unwrap_or(before), os_time)
        }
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

    /// The client's instant at which the operating system's clock reads `stamp`, or `None` where
    /// the client's clock cannot hold it: before its origin.
    pub(crate) fn instant(self, stamp: Duration) -> Option<Instant> {
        match stamp.checked_sub(self.os_time) {
            Some(after) => self.program.checked_add(after),
            None => self.program.checked_sub(self.os_time - stamp),
        }
    }

    /// The instant of an event stamped `stamp` on the operating system's clock, which the pairing
    /// was read after: as long before the client's reading as `stamp` is before the operating
    /// system's. A stamp after the reading, or one that reaches before the client clock's origin,
    /// is the client's reading.
    pub(crate) fn arrival(self, stamp: Duration) -> Instant {
        self.instant(stamp)
            .map_or(self.program, |at| at.min(self.program))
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
    /// clock; `now` for one with no stamp. A fresh pairing comes from `pair` when the kept one is
    /// stale: one reading of the operating system's clock, not one per event. With no pairing to
    /// be had the event is at `now`.
    ///
    /// The instant is never after `now`. It may be before the one given to the event ahead, when
    /// two pairings place events by readings of two clocks that were not taken at one instant: the
    /// input's sink brings it up to that one.
    pub(crate) fn arrival(
        &mut self,
        stamp: Option<Duration>,
        now: Instant,
        pair: impl FnOnce() -> Option<Pairing>,
    ) -> Instant {
        let Some(stamp) = stamp else {
            return now;
        };
        if self.is_stale(stamp, now) {
            self.pairing = pair().map(|pairing| (pairing, now));
        }
        self.pairing
            .map_or(now, |(pairing, _)| pairing.arrival(stamp))
            .min(now)
    }
}

/// When the operating system is to send what one output schedules: a pairing kept while the clocks
/// keep step.
///
/// A pairing read afresh for each call would differ from the one before by the error of reading
/// two clocks, so what is sent for one time in two calls could leave in either order: the end of a
/// note before its start. By one pairing, one instant is always one reading, and a later instant
/// never an earlier one.
///
/// The clocks do not keep step for ever: one that stops across a sleep, or is slewed, runs away
/// from the pairing, which is then read again. The new pairing may place an instant earlier than the
/// one before did, so nothing departs before what was scheduled for an instant no later than its own.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Departures {
    pairing: Option<Pairing>,
    /// The latest instant that was scheduled, and its departure.
    last: Option<(Instant, Duration)>,
}

impl Departures {
    /// The operating system clock's reading at `at`. `latest` is a pairing read now, which takes
    /// the place of the kept one if the clocks have run apart by more than [`MAX_DRIFT`] and what
    /// the reading may be wrong by.
    pub(crate) fn departure(&mut self, at: Instant, latest: Pairing) -> Duration {
        let kept = self.pairing.filter(|kept| {
            let drift = kept.departure(latest.program).abs_diff(latest.os_time);
            drift <= MAX_DRIFT + latest.uncertainty
        });
        let departure = self.pairing.insert(kept.unwrap_or(latest)).departure(at);
        match self.last {
            Some((last_at, _)) if at < last_at => departure,
            last => {
                let departure = last.map_or(departure, |(_, last)| departure.max(last));
                self.last = Some((at, departure));
                departure
            }
        }
    }
}

/// How long after its stamp an event of a [`PortStart`] may be seen before the stamp is not
/// trusted: a handler that late has been starved, or the stamp's clock has run apart from the
/// client's by that much.
#[cfg(any(winmm_backend, test))]
const MAX_LATENESS: Duration = Duration::from_secs(1);

/// The pairing of a clock that only says how long a port has run: the start is read just before
/// the port starts, so no event is stamped before it.
///
/// An event seen before its stamp (the start was read late) or more than [`MAX_LATENESS`] after
/// it (the clocks have run apart) is paired anew with the moment it was seen, and the events after
/// it are placed against that.
#[cfg(any(winmm_backend, test))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct PortStart {
    pairing: Pairing,
}

#[cfg(any(winmm_backend, test))]
impl PortStart {
    /// A port that starts at `start`.
    pub(crate) const fn new(start: Instant) -> Self {
        Self {
            pairing: Pairing::new(start, Duration::ZERO),
        }
    }

    /// The instant an event stamped `stamped` after the start arrived, seen at `now`: never after
    /// `now`.
    pub(crate) fn arrival(&mut self, stamped: Duration, now: Instant) -> Instant {
        if let Some(at) = self.pairing.instant(stamped)
            && at <= now
            && now.saturating_duration_since(at) <= MAX_LATENESS
        {
            return at;
        }
        self.pairing = Pairing::new(now, stamped);
        now
    }
}

#[cfg(test)]
mod tests;
