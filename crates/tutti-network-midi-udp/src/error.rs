//! [`Error`]: why a send through a link failed.

use std::io;
use tutti_network_midi::session::SendError;
use tutti_ump::Ump;

/// Why [`NetworkLink::send`](crate::NetworkLink::send) or [`send_at`](crate::NetworkLink::send_at)
/// failed: the endpoint refused the packets, the socket could not send what the endpoint queued,
/// or the link holds as many timed packets as it may.
///
/// # Examples
///
/// ```no_run
/// use tutti_network_midi_udp::{Error, NetworkLink};
/// # fn demo(link: NetworkLink<tutti_network_midi::Client>, packets: &[tutti_ump::Ump]) {
/// match link.send(packets) {
///     Ok(()) => {}
///     Err(Error::Endpoint(_)) => { /* no Session is open: wait for `Event::Established` */ }
///     Err(Error::Socket(e)) => eprintln!("the socket failed: {e}"),
///     Err(Error::HeldFull(refused)) => eprintln!("{} packets refused", refused.len()),
/// }
/// # }
/// ```
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The endpoint refused the packets: no Session is Established.
    #[error("the endpoint refused the packets")]
    Endpoint(#[source] SendError),
    /// The socket failed to send.
    #[error("the socket failed to send")]
    Socket(#[source] io::Error),
    /// [`send_at`](crate::NetworkLink::send_at) holds as many UMP packets as the builder's
    /// [`held_capacity`](crate::Builder::held_capacity) allows, so none of this call's was held:
    /// they are returned.
    #[error("the link holds as many packets as its capacity, so {} were refused", .0.len())]
    HeldFull(Vec<Ump>),
}
