//! [`OutputState`]: what an output and the backend that serves it share.

use std::sync::Arc;

use tutti_rt_lock::Mutex;
use tutti_ump::tutti_units::Losses;

use crate::status::Status;

/// What an output and its backend share: the packets taken and not sent, and whether it is
/// closed.
#[derive(Debug)]
pub(crate) struct OutputState {
    unsent: Mutex<Losses>,
    pub(crate) status: Arc<Status>,
}

impl OutputState {
    /// The state of an output; `status` is shared with the input half of a
    /// [`VirtualEndpoint`](crate::VirtualEndpoint).
    pub(crate) fn new(status: Arc<Status>) -> Self {
        let state = Self {
            unsent: Mutex::new(Losses::ZERO),
            status,
        };
        crate::warm::lock_once(&state.unsent);
        state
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
