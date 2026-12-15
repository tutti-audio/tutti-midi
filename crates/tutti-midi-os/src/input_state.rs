//! [`InputState`]: what an input and the thread that reads it share.

use std::sync::Arc;

use tutti_ump::stream::Protocol;

use crate::queue::Queue;
use crate::status::Status;
use crate::{Arrival, PortHandle};

/// What an input and its thread share: the arrivals, and whether it is closed.
#[derive(Debug)]
pub(crate) struct InputState {
    pub(crate) port: PortHandle,
    pub(crate) protocol: Protocol,
    pub(crate) arrivals: Queue<Arrival>,
    pub(crate) status: Arc<Status>,
}

impl InputState {
    /// The state of an input of `port`, in `protocol`; `status` is shared with the output half
    /// of a [`VirtualEndpoint`](crate::VirtualEndpoint).
    pub(crate) fn new(
        port: PortHandle,
        protocol: Protocol,
        capacity: usize,
        status: Arc<Status>,
    ) -> Self {
        Self {
            port,
            protocol,
            arrivals: Queue::new(capacity),
            status,
        }
    }
}
