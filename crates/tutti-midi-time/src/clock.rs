//! [`Clock`]: the program clock as [`Instant`]s counted from an origin.

use std::time::Duration;

use tutti_ump::Instant;

/// The program clock (`web_time::Instant`, which is `std`'s off the web) read as microseconds
/// since the origin taken when the clock was made. It is the one place the program clock's
/// readings become the [`Instant`]s an API hands out.
///
/// # Examples
///
/// ```
/// use tutti_midi_time::Clock;
///
/// let clock = Clock::new();
/// let first = clock.now();
/// assert!(clock.now() >= first);
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    origin: web_time::Instant,
}

impl Clock {
    /// A clock whose origin is now.
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: web_time::Instant::now(),
        }
    }

    /// The current instant: [`at`](Self::at) the program clock's reading now.
    #[must_use]
    pub fn now(self) -> Instant {
        self.at(web_time::Instant::now())
    }

    /// The instant of a reading of the program clock; one before the origin is the origin, and
    /// one more than `u64::MAX` microseconds (about 584,942 years) past it saturates there. A
    /// reading of the running program clock is never that far.
    #[must_use]
    pub fn at(self, reading: web_time::Instant) -> Instant {
        let micros = reading.saturating_duration_since(self.origin).as_micros();
        Instant::from_micros(u64::try_from(micros).unwrap_or(u64::MAX))
    }

    /// The reading of the program clock at `instant`, or `None` where it is past what the program
    /// clock holds.
    ///
    /// On a 64-bit target the program clock holds every `Instant`, up to `u64::MAX` microseconds
    /// past the origin, so `None` is returned only on a target whose clock counts fewer years.
    #[must_use]
    pub fn to_os(self, instant: Instant) -> Option<web_time::Instant> {
        self.origin
            .checked_add(Duration::from_micros(instant.as_micros()))
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
