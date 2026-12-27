//! [`InputSink`] and [`OutputSink`]: what an opened input or output reaches its shared state
//! through.

use std::sync::Arc;

use tutti_ump::Instant;
use tutti_ump::tutti_units::Losses;

use crate::core::Core;
use crate::input_state::InputState;
use crate::output_state::OutputState;
use crate::{Arrival, Error};

/// Where a backend delivers what an input receives.
///
/// [`ClientInterface::open_input`](crate::custom::ClientInterface::open_input) gets one for each
/// input. It is cheap to clone, `Send` and `Sync` (except on the web), and never blocks.
///
/// Once the input is closed, by the application, an error, a lost port or a closed client,
/// [`push`](Self::push) and [`lose`](Self::lose) do nothing. What arrives then is neither
/// delivered nor counted.
#[derive(Clone, Debug)]
pub struct InputSink {
    core: Arc<Core>,
    state: Arc<InputState>,
}

impl InputSink {
    pub(crate) fn new(core: Arc<Core>, state: Arc<InputState>) -> Self {
        Self { core, state }
    }

    /// Queues `arrival` for [`Input::next_event`](crate::Input::next_event).
    ///
    /// It does not call the notify function: call [`notify`](Self::notify) once after a batch.
    ///
    /// The time is moved, if needed, into the range from the previous arrival's time to now, so
    /// times never run backward or ahead of the clock. A packet the port's protocol does not use is
    /// counted lost instead. So is one that finds the queue full, at
    /// [`Settings::event_capacity`](crate::custom::Settings::event_capacity).
    ///
    /// # Examples
    ///
    /// An input that has one packet waiting when it is opened:
    ///
    /// ```
    /// use tutti_midi_os::custom::{
    ///     ClientInterface, InputHandle, InputInterface, Listing, OpenInput, OpenOutput, OutputHandle,
    /// };
    /// use tutti_midi_os::tutti_ump::Ump;
    /// use tutti_midi_os::{Arrival, Builder, Error, OsPortIdentity, Port, PortDirection, PortId};
    ///
    /// #[derive(Debug)]
    /// struct Waiting;
    ///
    /// impl InputInterface for Waiting {
    ///     fn close(&self) -> Result<(), Error> {
    ///         Ok(())
    ///     }
    /// }
    ///
    /// #[derive(Debug)]
    /// struct Replay;
    ///
    /// impl ClientInterface for Replay {
    ///     fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
    ///         let sink = request.sink;
    ///         sink.push(Arrival::new(Ump::masked([0x2090_3C64, 0, 0, 0]), sink.now()));
    ///         // Once for the batch: the application's function may run.
    ///         sink.notify();
    ///         Ok(Waiting.into())
    ///     }
    ///
    ///     fn open_output(&self, _: OpenOutput<'_>) -> Result<OutputHandle, Error> {
    ///         Err(Error::Unsupported("no output"))
    ///     }
    /// }
    ///
    /// # fn main() -> Result<(), Error> {
    /// let client = Builder::new()
    ///     .custom(|context| {
    ///         let port = Port::new(
    ///             PortId::from(1),
    ///             OsPortIdentity::Other("replay".into()),
    ///             "Replay",
    ///             PortDirection::Input,
    ///         );
    ///         context.list(Listing::new(vec![port]));
    ///         Ok(Replay)
    ///     })
    ///     .open()?;
    /// let input = client.open_input(PortId::from(1))?;
    /// assert!(input.next_event().is_some());
    /// # Ok(())
    /// # }
    /// ```
    pub fn push(&self, arrival: Arrival) {
        if !self.is_closed() {
            self.state.push(arrival, self.core.clock.now());
        }
    }

    /// Counts data that never reached the queue.
    ///
    /// For instance, data that was unreadable or invalid, or that the system's own buffer overran.
    /// Call [`notify`](Self::notify) after it, so that the application can end the notes whose end
    /// was lost.
    ///
    /// # Examples
    ///
    /// ```
    /// # use tutti_midi_os::custom::InputSink;
    /// use tutti_midi_os::tutti_ump::tutti_units::Losses;
    ///
    /// fn buffer_overran(sink: &InputSink) {
    ///     sink.lose(Losses::lost(1));
    /// }
    /// ```
    pub fn lose(&self, losses: Losses) {
        if !self.is_closed() {
            self.state.lose(losses);
        }
    }

    /// Ends the input with `error`.
    ///
    /// [`Input::error`](crate::Input::error) returns the first one, the input is closed, and the
    /// notify function is called. It does nothing if the input is closed already.
    ///
    /// # Examples
    ///
    /// ```
    /// # use tutti_midi_os::custom::InputSink;
    /// use tutti_midi_os::Error;
    ///
    /// fn read_failed(sink: &InputSink, cause: std::io::Error) {
    ///     sink.fail(Error::from_os_call("read", cause.raw_os_error(), cause));
    /// }
    /// ```
    pub fn fail(&self, error: Error) {
        if self.is_closed() {
            return;
        }
        if self.state.status.fail(error) {
            let _ = self.core.call_hook();
        }
    }

    /// Calls the notify function: something may be waiting in this input.
    ///
    /// It does nothing if the input is closed. If the function panics, this input ends with
    /// [`Error::Panicked`]. Hold none of your own locks while calling it.
    ///
    /// See [`push`](Self::push) for an example.
    pub fn notify(&self) {
        if !self.is_closed() && !self.core.call_hook() {
            self.state.status.fail(Error::Panicked);
        }
    }

    /// Returns `true` if the input was closed, by anyone or anything. Stop reading for it.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.state.status.is_closed() || self.core.is_closed()
    }

    /// Returns the client's current time, to stamp an [`Arrival`] with.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.core.clock.now()
    }
}

/// Where a backend reports what an output could not send.
///
/// [`ClientInterface::open_output`](crate::custom::ClientInterface::open_output) gets one for each
/// output. It is cheap to clone, `Send` and `Sync` (except on the web), and never blocks.
#[derive(Clone, Debug)]
pub struct OutputSink {
    core: Arc<Core>,
    state: Arc<OutputState>,
}

impl OutputSink {
    pub(crate) fn new(core: Arc<Core>, state: Arc<OutputState>) -> Self {
        Self { core, state }
    }

    /// Counts packets the output accepted and did not send.
    ///
    /// For instance: refused by the system when their time came, cut inside a message, or discarded
    /// at close. The application reads the count from [`Output::unsent`](crate::Output::unsent).
    ///
    /// # Examples
    ///
    /// ```
    /// # use tutti_midi_os::custom::OutputSink;
    /// use tutti_midi_os::tutti_ump::tutti_units::Losses;
    ///
    /// fn discarded_at_close(sink: &OutputSink, waiting: u64) {
    ///     sink.lose(Losses::lost(waiting));
    /// }
    /// ```
    pub fn lose(&self, losses: Losses) {
        self.state.lose(losses);
    }

    /// Ends the output with `error`.
    ///
    /// [`Output::error`](crate::Output::error) returns the first one, the output is closed, and the
    /// notify function is called on this thread. It does nothing if the output is closed already.
    /// See [`InputSink::fail`] for an example.
    pub fn fail(&self, error: Error) {
        if self.is_closed() {
            return;
        }
        if self.state.status.fail(error) {
            let _ = self.core.call_hook();
        }
    }

    /// Returns `true` if the output was closed, by anyone or anything.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.state.status.is_closed() || self.core.is_closed()
    }

    /// Returns the client's current time.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.core.clock.now()
    }
}

#[cfg(test)]
mod tests;
