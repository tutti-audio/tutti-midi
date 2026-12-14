//! [`Error`]: why a send through a link failed.

use std::io;
use tutti_network_midi::session::SendError;

/// Why [`NetworkLink::send`](crate::NetworkLink::send) or [`send_at`](crate::NetworkLink::send_at)
/// failed: the endpoint refused the packets, or the socket could not send what the endpoint
/// queued.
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
}
