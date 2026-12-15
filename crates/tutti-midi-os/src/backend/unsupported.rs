//! The backend of a target with no operating system MIDI service this crate speaks: it opens
//! nothing, so none of its types has a value.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;
use std::thread::JoinHandle;

use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::discovery::Endpoint;
use tutti_ump::stream::Protocol;
use tutti_ump::{Instant, Ump};

use crate::builder::Settings;
use crate::core::Core;
use crate::input_state::InputState;
use crate::output_state::OutputState;
use crate::{Error, Port, PortHandle};

/// Why [`open`] refuses: on Linux, that alsa-lib was missing or older than 1.2.13 when the crate
/// was built.
#[cfg(target_os = "linux")]
const REASON: &str = "no ALSA backend: this build had no alsa-lib 1.2.13 or newer";
#[cfg(not(target_os = "linux"))]
const REASON: &str = "no MIDI backend for this target";

/// What the client shares with its thread: nothing, since no client is made.
#[derive(Debug)]
pub(crate) struct Platform(Infallible);

impl Platform {
    pub(crate) fn backend(&self) -> crate::Backend {
        match self.0 {}
    }

    pub(crate) fn close(&self) -> Result<(), Error> {
        match self.0 {}
    }
}

/// What the thread owns: nothing.
#[derive(Debug)]
pub(crate) struct ThreadState(Infallible);

/// The backend half of an input.
#[derive(Debug)]
pub(crate) struct Input(Infallible);

impl Input {
    pub(crate) fn close(self) -> Result<(), Error> {
        match self.0 {}
    }
}

/// The backend half of an output.
#[derive(Debug)]
pub(crate) struct Output(Infallible);

impl Output {
    pub(crate) fn send(&self, _state: &OutputState, _packets: &[Ump]) -> Result<(), Error> {
        match self.0 {}
    }

    pub(crate) fn send_at(
        &self,
        _core: &Core,
        _state: &OutputState,
        _at: Instant,
        _packets: &[Ump],
    ) -> Result<(), TrySendError<()>> {
        match self.0 {}
    }

    pub(crate) fn scheduled(&self) -> usize {
        match self.0 {}
    }

    pub(crate) fn close(self) -> Result<(), Error> {
        match self.0 {}
    }
}

/// An Endpoint the system made, before it is attached to its queue.
#[derive(Debug)]
pub(crate) struct EndpointClient(Infallible);

impl EndpointClient {
    pub(crate) fn handle(&self) -> PortHandle {
        match self.0 {}
    }

    pub(crate) fn protocol(&self) -> Protocol {
        match self.0 {}
    }

    pub(crate) fn start(
        self,
        _core: &Arc<Core>,
        _input: &Arc<InputState>,
        _output: &Arc<OutputState>,
    ) -> (Output, Input) {
        match self.0 {}
    }
}

/// Refuses: this target has no backend.
pub(crate) fn open(_settings: &Settings) -> Result<(Platform, ThreadState), Error> {
    Err(Error::Unsupported(REASON))
}

/// Starts nothing.
pub(crate) fn spawn(_core: Arc<Core>, parts: ThreadState) -> Result<Option<JoinHandle<()>>, Error> {
    match parts.0 {}
}

pub(crate) fn open_input(
    _core: &Arc<Core>,
    _port: &Port,
    _state: &Arc<InputState>,
) -> Result<Input, Error> {
    Err(Error::Unsupported(REASON))
}

pub(crate) fn open_output(
    _core: &Arc<Core>,
    _port: &Port,
    _state: &Arc<OutputState>,
) -> Result<Output, Error> {
    Err(Error::Unsupported(REASON))
}

pub(crate) fn publish(
    _core: &Arc<Core>,
    _main: MainThreadMarker,
    _endpoint: &Endpoint,
) -> Result<EndpointClient, Error> {
    Err(Error::Unsupported(REASON))
}
