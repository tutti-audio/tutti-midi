//! [`InputSink`] and [`OutputSink`]: what an opened handle reaches its shared state through.

use std::sync::Arc;

use tutti_ump::Instant;
use tutti_ump::tutti_units::Losses;

use crate::core::Core;
use crate::input_state::InputState;
use crate::output_state::OutputState;
use crate::{Arrival, Error};

/// Where a backend puts what an input receives: the queue [`Input::next_event`](crate::Input::next_event)
/// reads, the input's losses and its error.
///
/// [`ClientInterface::open_input`](crate::custom::ClientInterface::open_input) gives one per input.
/// It is cheap to clone, `Send` and `Sync` (except on the web), and its methods never block. Once the input is closed
/// (by the application, by an error, because its port went away, or because the client closed) the
/// sink takes nothing more: [`push`](Self::push) and [`lose`](Self::lose) do nothing, so what
/// arrives after a close is not delivered and not counted, and nothing is delivered to a client that
/// is closed.
#[derive(Clone, Debug)]
pub struct InputSink {
    core: Arc<Core>,
    state: Arc<InputState>,
}

impl InputSink {
    pub(crate) fn new(core: Arc<Core>, state: Arc<InputState>) -> Self {
        Self { core, state }
    }

    /// Queues `arrival`, kept to what [`Arrival::at`](crate::Arrival) promises: its instant is
    /// brought into `[the instant of the one before it on this input, now]`, so a backend that
    /// stamps late or early still gives times that never run backward and are never ahead of the
    /// clock. A packet the input's port does not take (its
    /// [`Port::protocol`](crate::Port::protocol) does not use the message type: Type 0x4 on
    /// `Some(Protocol::Midi1)`, Type 0x2 on `Some(Protocol::Midi2)`) is counted lost and not
    /// queued; on an input whose protocol is `None` every packet is queued. If the queue holds
    /// [`Settings::event_capacity`](crate::custom::Settings::event_capacity) arrivals already, the
    /// arrival is counted in [`Input::losses`](crate::Input::losses) instead.
    ///
    /// It does not call the hook: call [`notify`](Self::notify) once after a batch.
    pub fn push(&self, arrival: Arrival) {
        if !self.is_closed() {
            self.state.push(arrival, self.core.clock.now());
        }
    }

    /// Counts `losses` of arrivals that never reached the queue: data the system delivered that
    /// was unreadable or invalid, or that its own buffer overran.
    pub fn lose(&self, losses: Losses) {
        if !self.is_closed() {
            self.state.lose(losses);
        }
    }

    /// Ends the input on `error`: [`Input::error`](crate::Input::error) reports the first one, the
    /// input reads closed, and the hook is called. It does nothing for an input that is closed
    /// already.
    pub fn fail(&self, error: Error) {
        if self.is_closed() {
            return;
        }
        if self.state.status.fail(error) {
            let _ = self.core.call_hook();
        }
    }

    /// Calls the hook: something may be waiting in this input. It does nothing for an input that is
    /// closed, which the application no longer reads. It never blocks, and a hook that panics ends
    /// this input with [`Error::Panicked`]. Call it with no lock of the backend's held.
    pub fn notify(&self) {
        if !self.is_closed() && !self.core.call_hook() {
            self.state.status.fail(Error::Panicked);
        }
    }

    /// Whether the input is closed: by the application, by an error, because its port went away,
    /// or because the client is closed. A backend that reads for it stops reading.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.state.status.is_closed() || self.core.is_closed()
    }

    /// The client's current time, for the instant an [`Arrival`] is stamped with.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.core.clock.now()
    }
}

/// Where a backend reports what an output could not send: the packets taken and not sent, and the
/// output's error.
///
/// [`ClientInterface::open_output`](crate::custom::ClientInterface::open_output) gives one per
/// output. It is cheap to clone, `Send` and `Sync` (except on the web), and its methods never block.
#[derive(Clone, Debug)]
pub struct OutputSink {
    core: Arc<Core>,
    state: Arc<OutputState>,
}

impl OutputSink {
    pub(crate) fn new(core: Arc<Core>, state: Arc<OutputState>) -> Self {
        Self { core, state }
    }

    /// Counts packets the output took and did not send, in [`Output::unsent`](crate::Output::unsent):
    /// refused by the system when their time came, cut inside a message, or discarded at close.
    pub fn lose(&self, losses: Losses) {
        self.state.lose(losses);
    }

    /// Ends the output on `error`: [`Output::error`](crate::Output::error) reports the first one,
    /// the output reads closed, and the hook is called, on the calling thread. It does nothing for
    /// an output that is closed already.
    pub fn fail(&self, error: Error) {
        if self.is_closed() {
            return;
        }
        if self.state.status.fail(error) {
            let _ = self.core.call_hook();
        }
    }

    /// Whether the output is closed: by the application, by an error, because its port went away,
    /// or because the client is closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.state.status.is_closed() || self.core.is_closed()
    }

    /// The client's current time.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.core.clock.now()
    }
}

#[cfg(test)]
mod tests;
