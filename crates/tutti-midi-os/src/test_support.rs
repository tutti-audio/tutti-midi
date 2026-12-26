//! What the unit tests of the backends build the client's shared state from: a [`Core`] with no
//! backend, the [`Context`] over it, and sinks to an input and an output whose state the test
//! reads.

use std::sync::Arc;

use crate::Builder;
use crate::core::Core;
use crate::custom::{Context, InputSink, OutputSink};
use crate::input_state::InputState;
use crate::notify::Notify;
use crate::output_state::OutputState;
use crate::packet_filter::PacketFilter;
use crate::status::Status;
use tutti_midi_time::Clock;
use tutti_ump::stream::Protocol;

/// A client's shared state with no backend on it.
pub(crate) struct Fixture {
    pub(crate) core: Arc<Core>,
    pub(crate) context: Context,
}

impl Fixture {
    /// Shared state with the settings `builder` holds and no hook.
    pub(crate) fn new(builder: &Builder) -> Self {
        Self::with_hook(builder, None)
    }

    /// Shared state with the settings `builder` holds, and `hook`.
    pub(crate) fn with_hook(builder: &Builder, hook: Option<Notify>) -> Self {
        let settings = builder.settings().expect("settings");
        let core = Arc::new(Core::new(Clock::new(), settings, hook));
        let context = Context::new(Arc::clone(&core));
        Self { core, context }
    }

    /// A sink to an input whose queue holds the client's `event_capacity` arrivals, and the state
    /// the test reads it from.
    pub(crate) fn input(&self) -> (InputSink, Arc<InputState>) {
        let state = Arc::new(InputState::new(
            self.core.settings.event_capacity,
            Arc::new(Status::default()),
            PacketFilter::new(Some(Protocol::Midi1), false),
        ));
        (
            InputSink::new(Arc::clone(&self.core), Arc::clone(&state)),
            state,
        )
    }

    /// A sink to an output, and the state the test reads it from.
    pub(crate) fn output(&self) -> (OutputSink, Arc<OutputState>) {
        let state = Arc::new(OutputState::new(Arc::new(Status::default())));
        (
            OutputSink::new(Arc::clone(&self.core), Arc::clone(&state)),
            state,
        )
    }
}
