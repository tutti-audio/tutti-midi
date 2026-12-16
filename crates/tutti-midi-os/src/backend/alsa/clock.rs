//! Pairing an ALSA queue's real time with the client's clock.

use tutti_alsa::{Client, Error, Queue};

use crate::pairing::Pairing;
use tutti_ump::Instant;

/// The queue's real time read between two readings of the client's clock, as a [`Pairing`].
///
/// # Errors
///
/// The code of the call that failed, where the sequencer will not give the queue's time.
pub(super) fn pair(
    now: impl Fn() -> Instant,
    queue: &mut Queue,
    client: &Client,
) -> Result<Pairing, Error> {
    Pairing::try_measure(now, || queue.now(client))
}
