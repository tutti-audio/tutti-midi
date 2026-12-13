//! [`Role`]: the endpoint of a Network MIDI 2.0 link is a Client or a Host (M2-124 §3), and the
//! socket loop drives either through the same calls.

use std::net::SocketAddr;
use tutti_network_midi::{Client, Event, Host, Transmit};
use tutti_ump::Instant;
use tutti_units::Losses;

/// What the socket loop drives: a [`Client`] or a [`Host`], whose machines take a datagram, the
/// time, and answer with datagrams to send and events to read.
///
/// [`Client`] and [`Host`], the two roles of M2-124 §3, implement it, and nothing else can: the
/// trait is sealed.
pub trait Role: sealed::Sealed {
    /// Feeds one datagram `from` a peer, received at `now`.
    fn on_message(&mut self, from: SocketAddr, datagram: &[u8], now: Instant);
    /// Handles time having passed up to `now`.
    fn on_timeout(&mut self, now: Instant);
    /// The next datagram to send, or `None` when nothing is queued.
    fn poll_transmit(&mut self) -> Option<Transmit>;
    /// The next event, or `None` when none is queued.
    fn poll_event(&mut self) -> Option<Event>;
    /// The events and packets the role lost.
    fn dropped(&self) -> Losses;
    /// When [`on_timeout`](Self::on_timeout) next has something to do.
    fn deadline(&self) -> Option<Instant>;
    /// Ends every Session with a Bye.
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
