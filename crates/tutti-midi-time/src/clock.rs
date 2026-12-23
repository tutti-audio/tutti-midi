//! [`Clock`]: the program clock as [`Instant`]s counted from an origin.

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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

    /// The current instant: [`to_instant`](Self::to_instant) the program clock's reading now.
    #[must_use]
    pub fn now(self) -> Instant {
        self.to_instant(web_time::Instant::now())
    }

    /// The instant of a reading of the program clock; one before the origin is the origin, and
    /// one more than `u64::MAX` microseconds (about 584,942 years) past it saturates there. A
    /// reading of the running program clock is never that far.
    #[must_use]
    pub fn to_instant(self, reading: web_time::Instant) -> Instant {
        let micros = reading.saturating_duration_since(self.origin).as_micros();
        Instant::from_micros(u64::try_from(micros).unwrap_or(u64::MAX))
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
