//! [`Clock`]: time as [`Instant`]s counted from when the clock was made.

use std::time::Duration;

use tutti_ump::Instant;

/// A clock that counts microseconds from the moment it was made.
///
/// Its readings are [`Instant`]s, the time type of MIDI packets. Make one when your transport
/// opens, and give every time it hands out from that one clock. Instants of two clocks cannot be
/// compared.
///
/// It reads the program's monotonic clock, which never goes backward.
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
///
/// # Platform-specific behavior
///
/// The clock is [`std::time::Instant`], whose system calls and behaviour std documents. On
/// `wasm32-unknown-unknown` it is the browser's clock, through the `web_time` crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Clock {
    origin: web_time::Instant,
}

impl Clock {
    /// Creates a clock that starts counting now.
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: web_time::Instant::now(),
        }
    }

    /// Returns the time now.
    ///
    /// # Examples
    ///
    /// See the [type's example](Self#examples).
    #[must_use]
    pub fn now(self) -> Instant {
        self.to_instant(web_time::Instant::now())
    }

    /// Converts a reading of the program's clock to this clock's time.
    ///
    /// Use it for a time you already have, such as when a packet was read. A reading from before
    /// the clock was made gives 0, and one more than `u64::MAX` microseconds after it (about
    /// 584,942 years) gives `u64::MAX`.
    ///
    /// # Platform-specific behavior
    ///
    /// `reading` is a `web_time::Instant`, which is [`std::time::Instant`] except on
    /// `wasm32-unknown-unknown`.
    ///
    /// # Examples
    ///
    /// A reading taken before the clock was made counts as the start:
    ///
    /// ```
    /// use tutti_midi_time::Clock;
    /// use tutti_ump::Instant;
    ///
    /// let before = std::time::Instant::now();
    /// let clock = Clock::new();
    /// assert_eq!(clock.to_instant(before), Instant::from_micros(0));
    /// ```
    #[must_use]
    pub fn to_instant(self, reading: web_time::Instant) -> Instant {
        let micros = reading.saturating_duration_since(self.origin).as_micros();
        Instant::from_micros(u64::try_from(micros).unwrap_or(u64::MAX))
    }

    /// Converts a time of this clock to the program's clock: the reading `instant` after the
    /// clock was made.
    ///
    /// It is exact: [`to_instant`](Self::to_instant) of the result is `instant`. Use it to
    /// compare a time of this clock, such as when a packet arrived, with a reading of your own.
    ///
    /// # Platform-specific behavior
    ///
    /// The result is a `web_time::Instant`, which is [`std::time::Instant`] except on
    /// `wasm32-unknown-unknown`.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_midi_time::Clock;
    /// use tutti_ump::Instant;
    ///
    /// let clock = Clock::new();
    /// let origin = clock.to_reading(Instant::from_micros(0));
    /// let later = clock.to_reading(Instant::from_micros(3_000));
    /// assert_eq!(later - origin, Duration::from_millis(3));
    /// ```
    #[must_use]
    pub fn to_reading(self, instant: Instant) -> web_time::Instant {
        self.origin + Duration::from_micros(instant.as_micros())
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
