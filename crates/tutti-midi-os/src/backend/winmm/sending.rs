//! What an output sends in a turn of the thread, and what it holds back.
//!
//! An output sends its packets in the order they are due, one at a time. A System Exclusive message
//! the driver has been handed and has not given back holds back that output's later packets, which
//! must wait until it is returned (`midiOutLongMsg` is asynchronous and a short message sent in the
//! middle of it would be mixed into it); no other output waits. The state of one output is this,
//! with no port in it, so what is sent when is decided without a driver.

use std::sync::Arc;

use tutti_ump::{Instant, Ump};

use super::outgoing::Outgoing;

/// The packets of the entry being sent, and where it is in them.
#[derive(Debug)]
struct Current {
    packets: Vec<Ump>,
    next: usize,
}

/// One output's place in what it has to send, and whether the driver holds a message of it.
#[derive(Debug)]
pub(super) struct Sending {
    outgoing: Arc<Outgoing>,
    current: Option<Current>,
    /// The time by which the driver must give back the System Exclusive message it was handed, on
    /// the thread's own clock.
    return_deadline: Option<web_time::Instant>,
}

impl Sending {
    pub(super) fn new(outgoing: Arc<Outgoing>) -> Self {
        Self {
            outgoing,
            current: None,
            return_deadline: None,
        }
    }

    /// The packet to write next at `now`: the next of the entry under way, or the first of the
    /// earliest entry that is due. `None` when nothing is due, and while the driver holds a message
    /// of this output, whatever is due.
    pub(super) fn next_packet(&mut self, now: Instant) -> Option<Ump> {
        if self.return_deadline.is_some() {
            return None;
        }
        loop {
            if self.current.is_none() {
                let entry = self.outgoing.take_due(now)?;
                self.current = Some(Current {
                    packets: entry.packets,
                    next: 0,
                });
            }
            let current = self.current.as_mut()?;
            if let Some(ump) = current.packets.get(current.next).copied() {
                current.next += 1;
                self.outgoing
                    .set_current(current.packets.len() - current.next);
                return Some(ump);
            }
            self.current = None;
            self.outgoing.set_current(0);
        }
    }

    /// Notes that the driver has been handed a System Exclusive message it must give back by
    /// `deadline`: this output sends nothing until [`mark_returned`](Self::mark_returned).
    pub(super) fn await_return(&mut self, deadline: web_time::Instant) {
        self.return_deadline = Some(deadline);
    }

    /// Notes that the driver has given the message back.
    pub(super) fn mark_returned(&mut self) {
        self.return_deadline = None;
    }

    /// The deadline of the message the driver holds, if it holds one.
    pub(super) fn return_deadline(&self) -> Option<web_time::Instant> {
        self.return_deadline
    }

    /// Whether there is nothing under way and nothing scheduled.
    pub(super) fn is_idle(&self) -> bool {
        self.current.is_none() && self.outgoing.next_due().is_none()
    }

    /// Gives up the entry under way, and returns how many of its packets were not sent.
    pub(super) fn abandon(&mut self) -> usize {
        let left = self.current.take().map_or(0, |current| {
            current.packets.len() - current.next.min(current.packets.len())
        });
        self.outgoing.set_current(0);
        left
    }
}

#[cfg(test)]
mod tests;
