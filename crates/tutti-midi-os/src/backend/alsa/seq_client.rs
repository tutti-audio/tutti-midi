//! [`SeqClient`]: an open sequencer client with the queue its port reads timestamps from, and the
//! signal that says it is closed.

use std::sync::Arc;

use tutti_alsa::{Client, Queue, UmpVersion};
use tutti_ump::stream::Protocol;

use super::own::OwnClient;
use crate::one_shot::OneShot;

/// Signals [`OneShot`] when it drops.
#[derive(Debug)]
struct SignalOnDrop(Arc<OneShot<()>>);

impl Drop for SignalOnDrop {
    fn drop(&mut self) {
        self.0.set(());
    }
}

/// An open client with its queue. It is shared by the thread, which reads, and by a
/// [`VirtualEndpoint`](crate::VirtualEndpoint)'s sender, which sends; each holds the lock for one
/// call.
///
/// The fields drop in order: the client closes, then it stops being this crate's, then the
/// signal that it is closed is given.
#[derive(Debug)]
pub(super) struct SeqClient {
    pub(super) client: Client,
    pub(super) queue: Queue,
    #[allow(dead_code, reason = "kept until the client is closed, for its drop")]
    own: OwnClient,
    #[allow(dead_code, reason = "kept until the client is closed, for its drop")]
    closed: SignalOnDrop,
}

impl SeqClient {
    pub(super) fn new(
        client: Client,
        queue: Queue,
        own: OwnClient,
        one_shot: Arc<OneShot<()>>,
    ) -> Self {
        Self {
            client,
            queue,
            own,
            closed: SignalOnDrop(one_shot),
        }
    }
}

/// The version a client is opened in for a port in `protocol`: MIDI 2.0 where it is in use, so the
/// kernel converts nothing the port speaks natively, and MIDI 1.0 otherwise (a legacy source arrives
/// as MIDI 1.0 UMP).
pub(super) fn version_for(protocol: Option<Protocol>) -> UmpVersion {
    match protocol {
        Some(Protocol::Midi2) => UmpVersion::Midi2,
        _ => UmpVersion::Midi1,
    }
}

#[cfg(test)]
mod tests;
