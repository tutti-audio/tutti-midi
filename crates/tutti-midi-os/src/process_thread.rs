//! [`ProcessThread`]: a thread started once for the rest of the process, where the system needs one
//! that outlives every client.

use std::io;
use std::sync::Arc;

use tutti_rt_lock::Mutex;

use crate::Error;

/// Whether the process's thread has been started. It is never joined.
#[derive(Debug)]
pub(crate) struct ProcessThread(Mutex<bool>);

impl ProcessThread {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(false))
    }

    /// Calls `spawn` if no earlier call of it started the thread. The handle it gives is dropped,
    /// so the thread is detached. Calls at the same time start one thread.
    ///
    /// # Errors
    ///
    /// [`Error::Thread`] if `spawn` fails. The thread is then not started, and the next call tries
    /// again.
    pub(crate) fn start<T>(&self, spawn: impl FnOnce() -> io::Result<T>) -> Result<(), Error> {
        let mut started = self.0.lock();
        if !*started {
            drop(spawn().map_err(|error| Error::Thread(Arc::new(error)))?);
            *started = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
