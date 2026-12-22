//! How the thread waits: a park, which a wake ends, until what is due is near, then short sleeps.
//!
//! `park_timeout` returns at once when the thread is unparked, but on Windows a timeout of its own
//! is as coarse as the system's tick. `std::thread::sleep` is on a high-resolution timer there, but
//! nothing ends it early. So the thread parks while there is time to spare and sleeps in slices at
//! the end, looking again after each.

use std::time::Duration;

/// More than one tick of Windows (15.6 ms), which a park may be late by.
const COARSE: Duration = Duration::from_millis(20);

/// The longest a wake waits for a sleep to end.
const SLICE: Duration = Duration::from_millis(1);

/// One wait of the thread, after which it looks at everything again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pause {
    /// Park for at most this long.
    Park(Duration),
    /// Sleep for this long.
    Sleep(Duration),
}

impl Pause {
    /// The wait when a packet is due in `due` (`None`: none is scheduled) and the ports are looked at
    /// again in `look`. Only a packet is worth a precise wait: a look may be a tick late.
    pub(super) fn new(due: Option<Duration>, look: Duration) -> Self {
        match due {
            Some(due) if due <= COARSE => Self::Sleep(due.min(look).min(SLICE)),
            Some(due) => Self::Park((due - COARSE).min(look)),
            None => Self::Park(look),
        }
    }
}

#[cfg(test)]
mod tests;
