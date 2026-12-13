//! [`Role`]: the two ends of a Network MIDI 2.0 connection, a Client or a Host (M2-124 3), which a
//! link runs through the same calls.

use std::net::SocketAddr;
use tutti_network_midi::{Client, Event, Host, Transmit};
use tutti_ump::Instant;
use tutti_units::Losses;

/// The two ends of a Network MIDI 2.0 connection that a [`NetworkLink`](crate::NetworkLink) can
/// run: a [`Client`] or a [`Host`] (M2-124 3).
///
/// The trait is sealed: it exists so that `NetworkLink` can be generic over the two, and it
/// cannot be implemented outside this crate. To drive a link call the methods of [`Client`] or
/// [`Host`] through [`NetworkLink::with`](crate::NetworkLink::with), not these.
pub trait Role: sealed::Sealed {
    /// Handles a datagram received from `from` at time `now`.
    fn on_message(&mut self, from: SocketAddr, datagram: &[u8], now: Instant);
    /// Handles the passing of time up to `now`, for retransmissions and timeouts.
    fn on_timeout(&mut self, now: Instant);
    /// Returns the next datagram to send, or `None` if none is queued.
    fn poll_transmit(&mut self) -> Option<Transmit>;
    /// Returns the next event, or `None` if none is queued.
    fn poll_event(&mut self) -> Option<Event>;
    /// Returns how many events and packets were discarded.
    fn dropped(&self) -> Losses;
    /// Returns the time at which [`on_timeout`](Self::on_timeout) next has work to do, if any.
    fn deadline(&self) -> Option<Instant>;
    /// Ends every Session by sending a Bye.
    fn close_all(&mut self, now: Instant);
}

/// The private supertrait that keeps the roles to the crate's own.
pub(crate) mod sealed {
    pub trait Sealed {}
    impl Sealed for super::Client {}
    impl Sealed for super::Host {}
}

impl Role for Client {
    fn on_message(&mut self, from: SocketAddr, datagram: &[u8], now: Instant) {
        Client::on_message(self, from, datagram, now);
    }
    fn on_timeout(&mut self, now: Instant) {
        Client::on_timeout(self, now);
    }
    fn poll_transmit(&mut self) -> Option<Transmit> {
        Client::poll_transmit(self)
    }
    fn poll_event(&mut self) -> Option<Event> {
        Client::poll_event(self)
    }
    fn dropped(&self) -> Losses {
        Client::dropped(self)
    }
    fn deadline(&self) -> Option<Instant> {
        Client::deadline(self)
    }
    fn close_all(&mut self, now: Instant) {
        Client::close_all(self, now);
    }
}

impl Role for Host {
    fn on_message(&mut self, from: SocketAddr, datagram: &[u8], now: Instant) {
        Host::on_message(self, from, datagram, now);
    }
    fn on_timeout(&mut self, now: Instant) {
        Host::on_timeout(self, now);
    }
    fn poll_transmit(&mut self) -> Option<Transmit> {
        Host::poll_transmit(self)
    }
    fn poll_event(&mut self) -> Option<Event> {
        Host::poll_event(self)
    }
    fn dropped(&self) -> Losses {
        Host::dropped(self)
    }
    fn deadline(&self) -> Option<Instant> {
        Host::deadline(self)
    }
    fn close_all(&mut self, now: Instant) {
        Host::close_all(self, now);
    }
}
