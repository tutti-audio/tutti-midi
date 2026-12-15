//! [`Latch`]: a value given once, for the one that waits for it.

use std::time::Duration;

use tutti_rt_lock::{Condvar, Mutex};

/// A value that is set once and read by a waiter: the answer of a thread that finishes a release
/// the caller waits for. Setting it again changes nothing, so the first answer stays.
#[derive(Debug)]
pub(crate) struct Latch<T> {
    value: Mutex<Option<T>>,
    changed: Condvar,
}

impl<T> Default for Latch<T> {
    fn default() -> Self {
        Self {
            value: Mutex::new(None),
            changed: Condvar::new(),
        }
    }
}

impl<T: Clone> Latch<T> {
    /// Gives the value, and wakes every waiter. Does nothing if a value was given.
    pub(crate) fn set(&self, value: T) {
        {
            let mut held = self.value.lock();
            if held.is_none() {
                *held = Some(value);
            }
        }
        self.changed.notify_all();
    }

    /// Waits until a value is given, for at most `timeout`. Returns it, or `None` at the bound.
    pub(crate) fn wait(&self, timeout: Duration) -> Option<T> {
        let (value, _) = self
            .changed
            .wait_timeout_while(self.value.lock(), timeout, |value| value.is_none());
        value.clone()
    }
}

#[cfg(test)]
mod tests;
