//! [`InputState`]: what an input and the backend that delivers to it share.

use std::sync::Arc;

use crossbeam_queue::ArrayQueue;
use tutti_rt_gauge::Tally;

use tutti_rt_lock::Mutex;
use tutti_ump::Instant;
use tutti_ump::tutti_units::Losses;

use crate::Arrival;
use crate::midi1::has_midi1_form;
use crate::queue::push_or_lose;
use crate::status::Status;

/// What an input and its backend share: the arrivals, and whether it is closed.
#[derive(Debug)]
pub(crate) struct InputState {
    pub(crate) arrivals: ArrayQueue<Arrival>,
    /// The arrivals lost: refused by a full queue, or that never reached it.
    lost: Tally<Losses>,
    pub(crate) status: Arc<Status>,
    /// Whether the input takes packets with a MIDI 1.0 form only: it is a MIDI 1.0 port of a backend
    /// that does not speak MIDI 2.0.
    midi1_only: bool,
    /// The instant of the last arrival queued: the next is never before it. Kept locked across the push, so
    /// two threads that push keep the order of the queue.
    last: Mutex<Instant>,
}

impl InputState {
    /// The state of an input whose queue holds `capacity` arrivals, which takes packets with a MIDI 1.0
    /// form only if `midi1_only`; `status` is shared with the output half of a
    /// [`VirtualEndpoint`](crate::VirtualEndpoint).
    pub(crate) fn new(capacity: usize, status: Arc<Status>, midi1_only: bool) -> Self {
        let state = Self {
            arrivals: ArrayQueue::new(capacity),
            lost: Tally::new(),
            status,
            midi1_only,
            last: Mutex::new(Instant::from_micros(0)),
        };
        crate::warm::lock_once(&state.last);
        state
    }

    /// Queues `arrival` at an instant within `[the last queued, now]`; a packet with no MIDI 1.0 form
    /// on an input that takes none other is counted lost instead.
    pub(crate) fn push(&self, arrival: Arrival, now: Instant) {
        if self.midi1_only && !has_midi1_form(arrival.ump) {
            self.lose(Losses::lost(1));
            return;
        }
        let mut last = self.last.lock();
        let at = arrival.at.min(now).max(*last);
        *last = at;
        push_or_lose(&self.arrivals, &self.lost, Arrival::new(arrival.ump, at));
    }

    /// Counts `losses` of arrivals that never reached the queue.
    pub(crate) fn lose(&self, losses: Losses) {
        self.lost.add(losses);
    }

    /// The arrivals lost so far: cumulative, never reset on read.
    pub(crate) fn losses(&self) -> Losses {
        self.lost.get()
    }
}
