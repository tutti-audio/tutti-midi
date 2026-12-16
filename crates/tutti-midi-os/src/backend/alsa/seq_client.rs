//! [`SeqClient`]: an open sequencer client with the queue its port reads timestamps from, and the
//! signal that says it is closed.

use std::fmt;
use std::os::fd::OwnedFd;
use std::sync::Arc;

use tutti_alsa::{Client, Queue, UmpVersion};
use tutti_ump::stream::Protocol;

use super::own::OwnClient;
use crate::one_shot::OneShot;

/// Calls what it holds when it drops.
struct SignalOnDrop(Option<Box<dyn FnOnce() + Send>>);

impl fmt::Debug for SignalOnDrop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignalOnDrop").finish_non_exhaustive()
    }
}

impl Drop for SignalOnDrop {
    fn drop(&mut self) {
        if let Some(signal) = self.0.take() {
            signal();
        }
    }
}

/// An open client with its queue. It is shared by the thread, which reads, and by a
/// [`VirtualEndpoint`](crate::VirtualEndpoint)'s sender, which sends; each holds the lock for one
/// call.
///
/// The fields drop in order: the duplicated input descriptors close, then the client closes (the
/// kernel releases a client when the last descriptor of it closes), then it stops being this
/// crate's, then the signal that it is closed is given.
#[derive(Debug)]
pub(super) struct SeqClient {
    /// The client's input descriptors, duplicated, which the thread waits on. They close before
    /// the client, so the signal that the client is closed is given after the kernel has let go.
    descriptors: Vec<OwnedFd>,
    pub(super) client: Client,
    pub(super) queue: Queue,
    #[allow(dead_code, reason = "kept until the client is closed, for its drop")]
    own: OwnClient,
    #[allow(dead_code, reason = "kept until the client is closed, for its drop")]
    closed: SignalOnDrop,
}

impl SeqClient {
    /// A client with the duplicated input `descriptors` the thread waits on (none for a client that
    /// only sends), whose release `one_shot` is set to say.
    pub(super) fn new(
        client: Client,
        queue: Queue,
        own: OwnClient,
        descriptors: Vec<OwnedFd>,
        one_shot: Arc<OneShot<()>>,
    ) -> Self {
        Self::signalling(client, queue, own, descriptors, move || one_shot.set(()))
    }

    /// A client that calls `closed` once it is released.
    pub(super) fn signalling(
        client: Client,
        queue: Queue,
        own: OwnClient,
        descriptors: Vec<OwnedFd>,
        closed: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            descriptors,
            client,
            queue,
            own,
            closed: SignalOnDrop(Some(Box::new(closed))),
        }
    }

    /// The descriptors of the client's input, to wait on.
    pub(super) fn descriptors(&self) -> &[OwnedFd] {
        &self.descriptors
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
