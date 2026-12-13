//! [`Outbox`]: the datagrams an endpoint queued, taken out under the link's lock and sent after it
//! is released.

use std::io;
use tutti_midi_network::{NetworkEndpoint, Transmit};
use tutti_units::Losses;

/// What the endpoint queued, in the order it queued it, until the socket has taken it.
///
/// One thread at a time holds the outbox (its lock is taken while the state lock still is, so the
/// order the endpoint queued in is the order datagrams are sent in) and sends from it with no state
/// lock held: a slow socket call never stops the endpoint or the readers of its events.
#[derive(Debug, Default)]
pub(crate) struct Outbox {
    /// The datagrams taken out and not yet sent; its room is kept between turns.
    transmits: Vec<Transmit>,
    /// Datagrams dropped because the OS refused them for their destination.
    sends_failed: Losses,
}

impl Outbox {
    pub(crate) const fn new() -> Self {
        Self {
            transmits: Vec::new(),
            sends_failed: Losses::ZERO,
        }
    }

    /// Takes every datagram `endpoint` has queued.
    pub(crate) fn take_from(&mut self, endpoint: &mut impl NetworkEndpoint) {
        while let Some(transmit) = endpoint.poll_transmit() {
            self.transmits.push(transmit);
        }
    }

    /// Sends what was taken, in order, through `send`. A datagram the OS refuses for its own
    /// destination is dropped and counted ([`is_per_destination`]); the rest still go.
    ///
    /// # Errors
    ///
    /// The first error that is the socket's, not a destination's; the link ends on it, so the
    /// datagrams after it are discarded.
    pub(crate) fn send(
        &mut self,
        mut send: impl FnMut(&Transmit) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut sent = Ok(());
        for transmit in self.transmits.drain(..) {
            if sent.is_err() {
                continue;
            }
            match send(&transmit) {
                Ok(()) => {}
                Err(e) if is_per_destination(e.kind()) => self.sends_failed += Losses::lost(1),
                Err(e) => sent = Err(e),
            }
        }
        sent
    }

    /// The datagrams dropped because the OS refused them for their destination.
    pub(crate) const fn sends_failed(&self) -> Losses {
        self.sends_failed
    }
}

/// Whether a send error is its destination's rather than the socket's: the
/// peer's host or network cannot be reached, the network is down for now, its
/// port refuses, or its address cannot be used. UDP drops such a datagram and
/// the link carries on; any
/// other kind (a permission, a closed descriptor, a buffer) is the socket's
/// and ends the link.
const fn is_per_destination(kind: io::ErrorKind) -> bool {
    matches!(
        kind,
        io::ErrorKind::HostUnreachable
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::NetworkDown
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::AddrNotAvailable
    )
}

#[cfg(test)]
mod tests;
