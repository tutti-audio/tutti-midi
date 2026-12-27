//! [`Role`]: the two ends of a Network MIDI 2.0 connection, a Client or a Host (M2-124 sections 2.1 and 2.2), which a
//! link runs through the same calls.

use std::net::SocketAddr;
use tutti_network_midi::session::SendError;
use tutti_network_midi::{Client, Endpoint, Host};
use tutti_ump::{Instant, Ump};

pub(crate) use sealed::Sealed;

/// Marks the two kinds of Network MIDI 2.0 device a [`NetworkLink`](crate::NetworkLink) can be: a
/// [`Client`], which connects to one Host, and a [`Host`], which accepts many Clients (M2-124
/// sections 2.1 and 2.2).
///
/// The link runs either through [`Endpoint`]. The trait is sealed: it cannot be implemented
/// outside this crate, and it has no methods of its own. Use the methods of `NetworkLink<Client>`
/// and `NetworkLink<Host>`.
pub trait Role: Endpoint + sealed::Sealed + Send + 'static {}

/// The private supertrait that keeps the roles to the crate's own, and says how each names whom
/// it sends to.
mod sealed {
    use super::*;

    pub trait Sealed {
        /// Whom a send is for: nobody to name for a Client, which has its Host alone, and the
        /// address of a Client for a Host.
        type Peer: Copy + core::fmt::Debug + Send + 'static;

        /// Queues `packets` for `peer`.
        ///
        /// # Errors
        ///
        /// No Session is Established with the peer, or the peer does not support UMP Data.
        fn send_packets(
            &mut self,
            now: Instant,
            peer: Self::Peer,
            packets: &[Ump],
        ) -> Result<(), SendError>;
    }
}

impl Role for Client {}
impl Role for Host {}

impl Sealed for Client {
    type Peer = ();

    fn send_packets(&mut self, now: Instant, (): (), packets: &[Ump]) -> Result<(), SendError> {
        Client::send(self, now, packets)
    }
}

impl Sealed for Host {
    type Peer = SocketAddr;

    fn send_packets(
        &mut self,
        now: Instant,
        peer: SocketAddr,
        packets: &[Ump],
    ) -> Result<(), SendError> {
        Host::send(self, now, peer, packets)
    }
}
