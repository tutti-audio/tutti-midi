//! [`Seq`]: an open sequencer client with the queue its port reads timestamps from, and the
//! signal that says it is closed.

use std::sync::Arc;
use std::time::Duration;

use tutti_alsa::{Client, Queue, UmpVersion};
use tutti_rt_lock::{Condvar, Mutex};
use tutti_ump::stream::Protocol;

use super::own::OwnClient;

/// Whether a client has been closed, for the one that waits for it.
#[derive(Debug, Default)]
pub(super) struct Released {
    closed: Mutex<bool>,
    changed: Condvar,
}

impl Released {
    fn signal(&self) {
        *self.closed.lock() = true;
        self.changed.notify_all();
    }

    /// Waits until the client is closed, for at most `timeout`. Returns whether it is.
    pub(super) fn wait(&self, timeout: Duration) -> bool {
        let (closed, _) = self
            .changed
            .wait_timeout_while(self.closed.lock(), timeout, |closed| !*closed);
        *closed
    }
}

/// Signals [`Released`] when it drops.
#[derive(Debug)]
struct SignalOnDrop(Arc<Released>);

impl Drop for SignalOnDrop {
    fn drop(&mut self) {
        self.0.signal();
    }
}

/// An open client with its queue. It is shared by the thread, which reads, and by a
/// [`VirtualEndpoint`](crate::VirtualEndpoint)'s sender, which sends; each holds the lock for one
/// call.
///
/// The fields drop in order: the client closes, then it stops being this crate's, then the
/// signal that it is closed is given.
#[derive(Debug)]
pub(super) struct Seq {
    pub(super) client: Client,
    pub(super) queue: Queue,
    #[allow(dead_code, reason = "held until the client is closed, for its drop")]
    own: OwnClient,
    #[allow(dead_code, reason = "held until the client is closed, for its drop")]
    closed: SignalOnDrop,
}

impl Seq {
    pub(super) fn new(
        client: Client,
        queue: Queue,
        own: OwnClient,
        released: Arc<Released>,
    ) -> Self {
        Self {
            client,
            queue,
            own,
            closed: SignalOnDrop(released),
        }
    }
}

/// The version a client is opened in for a port in `protocol`: the protocol in use, so the kernel
/// converts nothing the port speaks natively, and a legacy source arrives as MIDI 1.0 UMP.
pub(super) fn version_for(protocol: Protocol) -> UmpVersion {
    match protocol {
        Protocol::Midi2 => UmpVersion::Midi2,
        _ => UmpVersion::Midi1,
    }
}

#[cfg(test)]
mod tests;
