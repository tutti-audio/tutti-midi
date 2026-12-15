//! Pairing an ALSA queue's real time with the client's clock.

use tutti_alsa::{Client, Queue};

use crate::pairing::Pairing;
use crate::time::Clock;

/// The queue's real time read between two readings of the client's clock, as a [`Pairing`].
/// `None` where the sequencer will not say.
pub(super) fn pair(clock: Clock, queue: &mut Queue, client: &Client) -> Option<Pairing> {
    let before = clock.now();
    let reading = queue.now(client).ok()?;
    Some(Pairing::midpoint(before, clock.now(), reading))
}
