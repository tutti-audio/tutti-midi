//! [`OutputState`]: what an output and the thread that serves it share.

use std::sync::Arc;

use tutti_rt_lock::Mutex;
use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;

use crate::PortHandle;
use crate::status::Status;

/// What an output and the thread that serves it share: the packets taken and not sent, and
/// whether it is closed.
#[derive(Debug)]
pub(crate) struct OutputState {
    pub(crate) port: PortHandle,
    pub(crate) protocol: Protocol,
    unsent: Mutex<Losses>,
    pub(crate) status: Arc<Status>,
}

impl OutputState {
    /// The state of an output to `port`, in `protocol`; `status` is shared with the input half
    /// of a [`VirtualEndpoint`](crate::VirtualEndpoint).
    pub(crate) fn new(port: PortHandle, protocol: Protocol, status: Arc<Status>) -> Self {
        Self {
            port,
            protocol,
            unsent: Mutex::new(Losses::ZERO),
            status,
        }
    }

    /// The packets taken and then not sent.
    pub(crate) fn unsent(&self) -> Losses {
        *self.unsent.lock()
    }

    /// Counts packets taken and then not sent.
    pub(crate) fn lose(&self, losses: Losses) {
        *self.unsent.lock() += losses;
    }
}
