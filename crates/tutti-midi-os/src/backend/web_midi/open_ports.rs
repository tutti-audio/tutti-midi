//! How many handles of this client are open on each port, and which ports are closing.

/// The count of open handles on each `MIDIPort.id` an input was opened on. A `MIDIPort` is one
/// object for every handle of a client, so the port is closed when the last of them lets go, not
/// when the first does. A port that was closed is closing until the browser says it is closed (`C`
/// is what the browser gives for that, a promise): every handle opened on it in between waits for that
/// before it asks the browser to open the port, since an `open` that comes before the `close` is done
/// can be undone by it. A close that never settles keeps them waiting: the browser settles every close
/// it was given, and this crate does not guess at one that does not.
#[derive(Debug)]
pub(super) struct OpenPorts<C> {
    counts: Vec<(String, usize)>,
    /// The port, the number of its close, and what says when it is done.
    closing: Vec<(String, u64, C)>,
    counter: u64,
}

impl<C> Default for OpenPorts<C> {
    fn default() -> Self {
        Self {
            counts: Vec::new(),
            closing: Vec::new(),
            counter: 0,
        }
    }
}

impl<C: Clone> OpenPorts<C> {
    /// Notes that the port `key` was asked to close, and what says when it has. The port is closing
    /// until [`settled`](Self::settled) is told the number this returns; a later close of the same port
    /// replaces this one, and the browser does its closes in the order they were asked for.
    pub(super) fn closing(&mut self, key: &str, closed: C) -> u64 {
        self.counter += 1;
        self.closing.retain(|(known, _, _)| known != key);
        self.closing.push((key.to_owned(), self.counter, closed));
        self.counter
    }

    /// What says when the port `key` has closed, while it is closing: the latest close of it.
    pub(super) fn closed_when(&self, key: &str) -> Option<C> {
        self.closing
            .iter()
            .find(|(known, _, _)| known == key)
            .map(|(_, _, closed)| closed.clone())
    }

    /// Notes that the close numbered `number` of the port `key` settled. A close that a later one
    /// replaced leaves the later one.
    pub(super) fn settled(&mut self, key: &str, number: u64) {
        self.closing
            .retain(|(known, kept, _)| known != key || *kept != number);
    }

    /// How many handles are open on the port `key`.
    pub(super) fn count(&self, key: &str) -> usize {
        self.counts
            .iter()
            .find(|(known, _)| known == key)
            .map_or(0, |(_, count)| *count)
    }

    /// Notes a handle opened on the port `key`. The port stays closing until its close settles: the
    /// handle waits for that, as every handle opened meanwhile does.
    pub(super) fn opened(&mut self, key: &str) {
        match self.counts.iter_mut().find(|(known, _)| known == key) {
            Some((_, count)) => *count += 1,
            None => self.counts.push((key.to_owned(), 1)),
        }
    }

    /// Notes a handle on the port `key` let go. Returns whether it was the last: the port may close.
    /// A handle that was never noted is the last of none.
    pub(super) fn released(&mut self, key: &str) -> bool {
        let Some(at) = self.counts.iter().position(|(known, _)| known == key) else {
            return false;
        };
        self.counts[at].1 -= 1;
        if self.counts[at].1 == 0 {
            self.counts.swap_remove(at);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests;
