//! [`Role`]: the two ends of a Network MIDI 2.0 connection, a Client or a Host (M2-124 sections 2.1 and 2.2), which a
//! link runs through the same calls.

use std::net::SocketAddr;
use tutti_network_midi::session::SendError;
use tutti_network_midi::{Arrival, Client, Host, Transmit, bye, session};
use tutti_ump::{Instant, Ump};
use tutti_units::Losses;

pub(crate) use sealed::Sealed;

/// Marks the two kinds of Network MIDI 2.0 device a [`NetworkLink`](crate::NetworkLink) can be: a
/// [`Client`], which connects to one Host, and a [`Host`], which accepts many Clients (M2-124
/// sections 2.1 and 2.2).
///
/// The trait is sealed: it cannot be implemented outside this crate, and it has no methods of its
/// own. Use the methods of `NetworkLink<Client>` and `NetworkLink<Host>`.
pub trait Role: sealed::Sealed + Send + 'static {}

/// The private supertrait that keeps the roles to the crate's own, and has what the link calls
/// on a Client or a Host.
mod sealed {
    use super::*;

    pub trait Sealed {
        /// Handles a UDP packet received from `from` at time `now`.
        fn on_udp_packet(&mut self, from: SocketAddr, udp_packet: &[u8], now: Instant);
        /// Handles the passing of time up to `now`, for retransmissions and timeouts.
        fn on_timeout(&mut self, now: Instant);
        /// Queues `packets` for the peer: a Host's `peer`, or the Host of a Client, which has no
        /// other and ignores `peer`. A Host given no `peer` refuses as if it had no Session.
        ///
        /// # Errors
        ///
        /// No Session is Established with the peer.
        fn send_packets(
            &mut self,
            now: Instant,
            peer: Option<SocketAddr>,
            packets: &[Ump],
        ) -> Result<(), SendError>;
        /// Returns the next UDP packet to send, or `None` if none is queued.
        fn next_transmit(&mut self) -> Option<Transmit>;
        /// Returns the next event with the time it was queued, or `None` if none is queued.
        fn next_event(&mut self) -> Option<Arrival>;
        /// Returns how many events and packets were discarded.
        fn losses(&self) -> Losses;
        /// Returns the time at which [`on_timeout`](Self::on_timeout) next has work to do, if any.
        fn deadline(&self) -> Option<Instant>;
        /// Ends every Session with a Bye whose reason is Power Down (M2-124 6.16, Table 27): the one
        /// of a Client, or one for each Session a Host has, a pending Invitation included.
        fn power_down(&mut self, now: Instant);
        /// Returns whether the endpoint has no Session, no Invitation and no unanswered Bye: a
        /// closed link is done once this is true.
        fn is_idle(&self) -> bool;
        /// Returns whether the endpoint has a Session, an Invitation or an unanswered Bye with
        /// `peer`.
        fn has_session_with(&self, peer: SocketAddr) -> bool;
    }
}

/// The reason a Client's Bye gives: `ended` for a Session, and Invitation Canceled (0x80, Table
/// 27) while its Invitation is pending. A Client is `PendingInvitation` for the whole exchange of
/// an Invitation, authentication included; `AuthenticationRequired` is a Host's state. M2-124 section 6.4: "If the Client considers the
/// Invitation failed, the Client shall terminate the Invitation with a Bye Command with reason
/// 0x80 (Invitation Canceled)."
pub(crate) fn bye_reason(client: &Client, ended: bye::Reason) -> bye::Reason {
    match client.state() {
        session::State::PendingInvitation => bye::Reason::InvitationCanceled,
        _ => ended,
    }
}

impl Role for Client {}
impl Role for Host {}

impl Sealed for Client {
    fn on_udp_packet(&mut self, from: SocketAddr, udp_packet: &[u8], now: Instant) {
        Client::on_udp_packet(self, from, udp_packet, now);
    }
    fn on_timeout(&mut self, now: Instant) {
        Client::on_timeout(self, now);
    }
    fn send_packets(
        &mut self,
        now: Instant,
        _peer: Option<SocketAddr>,
        packets: &[Ump],
    ) -> Result<(), SendError> {
        Client::send(self, now, packets)
    }
    fn next_transmit(&mut self) -> Option<Transmit> {
        Client::next_transmit(self)
    }
    fn next_event(&mut self) -> Option<Arrival> {
        Client::next_event(self)
    }
    fn losses(&self) -> Losses {
        Client::losses(self)
    }
    fn deadline(&self) -> Option<Instant> {
        Client::deadline(self)
    }
    fn power_down(&mut self, now: Instant) {
        let reason = bye_reason(self, bye::Reason::PowerDown);
        Client::close(self, now, reason);
    }
    fn is_idle(&self) -> bool {
        Client::state(self) == session::State::Idle
    }
    fn has_session_with(&self, _peer: SocketAddr) -> bool {
        // A Client talks to its Host's address alone, and ignores any other.
        !Sealed::is_idle(self)
    }
}

impl Sealed for Host {
    fn on_udp_packet(&mut self, from: SocketAddr, udp_packet: &[u8], now: Instant) {
        Host::on_udp_packet(self, from, udp_packet, now);
    }
    fn on_timeout(&mut self, now: Instant) {
        Host::on_timeout(self, now);
    }
    fn send_packets(
        &mut self,
        now: Instant,
        peer: Option<SocketAddr>,
        packets: &[Ump],
    ) -> Result<(), SendError> {
        match peer {
            Some(peer) => Host::send(self, now, peer, packets),
            None => Err(SendError::SessionNotEstablished {
                state: session::State::Idle,
            }),
        }
    }
    fn next_transmit(&mut self) -> Option<Transmit> {
        Host::next_transmit(self)
    }
    fn next_event(&mut self) -> Option<Arrival> {
        Host::next_event(self)
    }
    fn losses(&self) -> Losses {
        Host::losses(self)
    }
    fn deadline(&self) -> Option<Instant> {
        Host::deadline(self)
    }
    fn power_down(&mut self, now: Instant) {
        let peers: Vec<SocketAddr> = Host::sessions(self).collect();
        for peer in peers {
            Host::close(self, now, peer, bye::Reason::PowerDown);
        }
    }
    fn is_idle(&self) -> bool {
        Host::session_count(self) == 0
    }
    fn has_session_with(&self, peer: SocketAddr) -> bool {
        Host::state(self, peer) != session::State::Idle
    }
}
