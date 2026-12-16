//! [`Status`]: whether a client or a handle is closed, and why it ended.

use tutti_rt_lock::Mutex;

use crate::Error;

/// Whether a client or a handle is closed, and why it ended if it ended on an error.
#[derive(Debug)]
pub(crate) struct Status(Mutex<Ended>);

impl Default for Status {
    fn default() -> Self {
        let status = Self(Mutex::new(Ended::default()));
        crate::warm::lock_once(&status.0);
        status
    }
}

#[derive(Debug, Default)]
struct Ended {
    closed: bool,
    error: Option<Error>,
}

impl Status {
    pub(crate) fn is_closed(&self) -> bool {
        self.0.lock().closed
    }

    /// The first error that ended it.
    pub(crate) fn error(&self) -> Option<Error> {
        self.0.lock().error.clone()
    }

    /// Closes it. Returns whether it was open.
    pub(crate) fn close(&self) -> bool {
        !std::mem::replace(&mut self.0.lock().closed, true)
    }

    /// Ends it on `error`, which is kept if it is the first. Returns whether it was open.
    pub(crate) fn fail(&self, error: Error) -> bool {
        let mut ended = self.0.lock();
        ended.error.get_or_insert(error);
        !std::mem::replace(&mut ended.closed, true)
    }
}

#[cfg(test)]
mod tests;
