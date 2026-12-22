//! How many read failures in a row a reader puts up with.

/// Read failures in a row a reader puts up with before it stops.
pub(super) const MAX_READ_FAILURES: usize = 8;

/// Read failures in a row, which end a reader at [`MAX_READ_FAILURES`]. A read that succeeds
/// starts the count again, so scattered failures in a long burst do not end the reader with
/// events unread.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ReadFailures(usize);

impl ReadFailures {
    /// Counts a failure; true when they reach the limit.
    pub(super) fn record_failure(&mut self) -> bool {
        self.0 += 1;
        self.0 >= MAX_READ_FAILURES
    }

    /// A read succeeded.
    pub(super) fn record_success(&mut self) {
        self.0 = 0;
    }
}

#[cfg(test)]
mod tests;
