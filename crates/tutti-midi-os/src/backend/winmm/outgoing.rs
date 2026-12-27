//! What an output's handle and the thread share: the packets it sends, waiting for their time, and
//! where the output is in its end.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tutti_rt_lock::Mutex;
use tutti_rt_metrics::{SharedCounterWriter, shared_counter};
use tutti_ump::assembler::prefix_len;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use crate::Error;
use crate::one_shot::OneShot;
use tutti_midi_time::{Entry, Schedule};

/// How the output has been asked to end; no request at all is `None` where it is kept, and packets
/// are taken and sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Closing {
    /// Closing: no packet is taken, and the output ends when what it holds has been sent.
    AfterSending,
    /// Dropped, or closing past its bound: what it holds is discarded and counted.
    Now,
}

/// Why a call took no packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// The schedule has no room for the call.
    Full,
    /// The output takes no more packets: it is ending, or it ended.
    Ended,
}

#[derive(Debug)]
struct Locked {
    schedule: Schedule<()>,
    accepting: bool,
    end: Option<Closing>,
}

/// The packets of one output that wait for their time, shared by the handle that fills them and
/// the thread that sends them.
#[derive(Debug)]
pub(super) struct Outgoing {
    locked: Mutex<Locked>,
    /// The packets the thread has taken from the schedule and not yet sent.
    current: AtomicUsize,
    /// The packets taken and not sent so far, counted as the thread counts them.
    lost: SharedCounterWriter<Losses>,
    /// What closing the port came to, given once, when the thread has released it.
    released: OneShot<Result<(), Error>>,
}

impl Outgoing {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            locked: Mutex::new(Locked {
                schedule: Schedule::new(capacity),
                accepting: true,
                end: None,
            }),
            current: AtomicUsize::new(0),
            lost: shared_counter().0,
            released: OneShot::default(),
        }
    }

    /// Schedules the whole of `packets` for `at`, or none of them.
    pub(super) fn push(&self, at: Instant, packets: &[Ump]) -> Result<(), Refusal> {
        let mut locked = self.locked.lock();
        if !locked.accepting {
            return Err(Refusal::Ended);
        }
        locked
            .schedule
            .push(at, (), packets)
            .map_err(|_| Refusal::Full)
    }

    /// Schedules for `at` as many whole messages of `packets` as the schedule has room for, and
    /// returns how many packets that is.
    pub(super) fn push_prefix(&self, at: Instant, packets: &[Ump]) -> Result<usize, Refusal> {
        let mut locked = self.locked.lock();
        if !locked.accepting {
            return Err(Refusal::Ended);
        }
        let taken = prefix_len(
            packets,
            |ump| *ump,
            locked.schedule.remaining_capacity(),
            |_| 1,
        );
        // The room was measured for exactly these packets, so the push is not refused.
        locked
            .schedule
            .push(at, (), &packets[..taken])
            .map_err(|_| Refusal::Full)?;
        Ok(taken)
    }

    /// The earliest entry that is due at `now`.
    pub(super) fn take_due(&self, now: Instant) -> Option<Entry<()>> {
        let mut locked = self.locked.lock();
        let entry = locked.schedule.take_due(now)?;
        self.current.store(entry.packets.len(), Ordering::Release);
        Some(entry)
    }

    /// How many packets of the entry the thread holds are not yet sent.
    pub(super) fn set_current(&self, packets: usize) {
        self.current.store(packets, Ordering::Release);
    }

    /// The time of the earliest entry waiting.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.locked.lock().schedule.deadline()
    }

    /// The packets waiting for their time or in the thread's hand.
    pub(super) fn len(&self) -> usize {
        self.locked.lock().schedule.len() + self.current.load(Ordering::Acquire)
    }

    pub(super) fn closing(&self) -> Option<Closing> {
        self.locked.lock().end
    }

    /// Asks the output to end as `end`. A close that is draining does not undo a discard.
    pub(super) fn request_close(&self, end: Closing) {
        let mut locked = self.locked.lock();
        if end == Closing::AfterSending {
            locked.accepting = false;
        }
        if end == Closing::Now || locked.end.is_none() {
            locked.end = Some(end);
        }
    }

    /// Takes no more packets, and removes what is waiting. Returns how many packets that was.
    pub(super) fn discard(&self) -> usize {
        let mut locked = self.locked.lock();
        locked.accepting = false;
        locked.schedule.clear()
    }

    /// Counts `losses` taken and not sent.
    pub(super) fn lose(&self, losses: Losses) {
        self.lost.add(losses);
    }

    /// The packets taken and not sent so far.
    pub(super) fn losses(&self) -> Losses {
        self.lost.reader().get()
    }

    /// Gives what closing the port came to.
    pub(super) fn release(&self, result: Result<(), Error>) {
        self.released.set(result);
    }

    /// Waits for the port to be released, for at most `timeout`.
    pub(super) fn wait_released(&self, timeout: Duration) -> Option<Result<(), Error>> {
        self.released.wait(timeout)
    }
}

#[cfg(test)]
mod tests;
