//! [`InputState`]: what an input and the thread that reads it share.

use std::sync::Arc;

use tutti_ump::stream::Protocol;

#[cfg(any(services_backend, winmm_backend))]
use crate::Error;
#[cfg(any(services_backend, winmm_backend))]
use crate::queue::Notify;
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

#[cfg(any(services_backend, winmm_backend))]
impl InputState {
    /// Calls the hook, from a thread of the operating system's that delivered to this input: a
    /// panic of the hook is contained and ends the input with [`Error::Panicked`].
    ///
    /// An input its application closed has no use for the hook: it is not called unless the input
    /// `ended` on this delivery, which the application is told of.
    pub(crate) fn wake(&self, notify: Option<&Notify>, ended: bool) {
        if !ended && self.status.is_closed() {
            return;
        }
        if let Some(notify) = notify
            && !notify.call_contained()
        {
            self.status.fail(Error::Panicked);
        }
    }
}
