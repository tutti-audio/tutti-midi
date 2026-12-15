//! The client's clock: [`tutti_ump::Instant`] counted from the moment the client was opened.

use tutti_ump::Instant;

/// A client's clock: the program clock (`web_time::Instant`, which is `std`'s off the web) read
/// as microseconds since the origin taken when the client was opened. It is the one place the
/// program clock's readings become the [`Instant`]s the API hands out.
///
/// This 25-line type is also kept, privately, by `tutti-network-midi-udp`; the two crates share
/// no code for it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clock {
    origin: web_time::Instant,
}

impl Clock {
    /// A clock whose origin is now.
    pub(crate) fn new() -> Self {
        Self {
            origin: web_time::Instant::now(),
        }
    }

    /// The client's current instant; microseconds past `u64::MAX` saturate.
    pub(crate) fn now(self) -> Instant {
        self.at(web_time::Instant::now())
    }

    /// The instant of a reading of the program clock; one before the origin is the origin.
    pub(crate) fn at(self, reading: web_time::Instant) -> Instant {
        let micros = reading.saturating_duration_since(self.origin).as_micros();
        Instant::from_micros(u64::try_from(micros).unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests;
