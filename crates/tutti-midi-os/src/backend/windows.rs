//! The Windows backends, and the choice between them.
//!
//! Windows MIDI Services (`midi_services`) and WinMM (`winmm`) are each a cargo feature, and both
//! may be on. The application chooses between the compiled ones when it opens, with
//! [`Builder::backend`](crate::Builder::backend); unspecified, it is the first of [`Backend::available`], Windows
//! MIDI Services if that is compiled in, else WinMM. A backend whose feature is off is refused by name,
//! and there is no fallback from one to the other: a service that is missing is
//! [`Error::Unavailable`], and the application may open the other.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;
use std::thread::JoinHandle;

use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::discovery::Endpoint;
use tutti_ump::stream::Protocol;
use tutti_ump::{Instant, Ump};

#[cfg(not(services_backend))]
use super::absent as services;
#[cfg(not(winmm_backend))]
use super::absent as winmm;
#[cfg(services_backend)]
use super::midi_services as services;
#[cfg(winmm_backend)]
use super::winmm;
use crate::builder::Settings;
use crate::core::Core;
use crate::input_state::InputState;
use crate::output_state::OutputState;
use crate::{Backend, Error, Port, PortHandle};

/// An Endpoint the system made, before it is attached to its queue: neither Windows backend makes
/// one, so none has a value.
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

/// Which backend a client opens: the one `backend` names if it is among `available`, else, with none
/// named, the first of them.
///
/// # Errors
///
/// [`Error::Unsupported`] naming the backend whose feature is off, or, with no `backend` given, that
/// neither is on.
pub(crate) fn chosen(backend: Option<Backend>, available: &[Backend]) -> Result<Backend, Error> {
    match backend {
        Some(backend) if available.contains(&backend) => Ok(backend),
        Some(backend) => Err(Error::Unsupported(backend.refusal())),
        None => available.first().copied().ok_or(Error::Unsupported(
            "no Windows MIDI backend: neither the `midi-services` nor the `winmm` feature is on",
        )),
    }
}

/// What the client shares with its handles.
#[derive(Clone, Debug)]
pub(crate) enum Platform {
    Services(services::Platform),
    WinMm(winmm::Platform),
}

impl Platform {
    /// The backend this platform is.
    pub(crate) fn backend(&self) -> Backend {
        match self {
            Self::Services(_) => Backend::MidiServices,
            Self::WinMm(_) => Backend::WinMm,
        }
    }

    /// Called when the client closes: the backend sees it.
    pub(crate) fn close(&self) -> Result<(), Error> {
        match self {
            Self::Services(platform) => platform.close(),
            Self::WinMm(platform) => platform.close(),
        }
    }
}

/// What the backend starts from.
#[derive(Debug)]
pub(crate) enum ThreadState {
    Services(services::ThreadState),
    WinMm(winmm::ThreadState),
}

/// The backend half of an input.
#[derive(Debug)]
pub(crate) enum Input {
    Services(services::Input),
    WinMm(winmm::Input),
}

impl Input {
    pub(crate) fn close(self) -> Result<(), Error> {
        match self {
            Self::Services(input) => input.close(),
            Self::WinMm(input) => input.close(),
        }
    }
}

/// The backend half of an output.
#[derive(Debug)]
pub(crate) enum Output {
    Services(services::Output),
    WinMm(winmm::Output),
}

impl Output {
    pub(crate) fn send(&self, state: &OutputState, packets: &[Ump]) -> Result<(), Error> {
        match self {
            Self::Services(output) => output.send(state, packets),
            Self::WinMm(output) => output.send(state, packets),
        }
    }

    pub(crate) fn send_at(
        &self,
        core: &Core,
        state: &OutputState,
        at: Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<()>> {
        match self {
            Self::Services(output) => output.send_at(core, state, at, packets),
            Self::WinMm(output) => output.send_at(core, state, at, packets),
        }
    }

    pub(crate) fn scheduled(&self) -> usize {
        match self {
            Self::Services(output) => output.scheduled(),
            Self::WinMm(output) => output.scheduled(),
        }
    }

    pub(crate) fn close(self) -> Result<(), Error> {
        match self {
            Self::Services(output) => output.close(),
            Self::WinMm(output) => output.close(),
        }
    }
}

/// Opens the backend `settings` choose.
///
/// # Errors
///
/// [`Error::Unsupported`] for a backend whose feature is off, and what the backend's own open
/// refuses with.
pub(crate) fn open(settings: &Settings) -> Result<(Platform, ThreadState), Error> {
    match chosen(settings.backend, Backend::available())? {
        Backend::MidiServices => {
            let (platform, parts) = services::open(settings)?;
            Ok((Platform::Services(platform), ThreadState::Services(parts)))
        }
        Backend::WinMm => {
            let (platform, parts) = winmm::open(settings)?;
            Ok((Platform::WinMm(platform), ThreadState::WinMm(parts)))
        }
    }
}

/// Starts what the backend needs a thread for: WinMM's thread, or Windows MIDI Services' watcher,
/// which has none.
///
/// # Errors
///
/// What the backend's start refuses with.
pub(crate) fn spawn(core: Arc<Core>, parts: ThreadState) -> Result<Option<JoinHandle<()>>, Error> {
    match parts {
        ThreadState::Services(parts) => services::spawn(core, parts),
        ThreadState::WinMm(parts) => winmm::spawn(core, parts),
    }
}

pub(crate) fn open_input(
    core: &Arc<Core>,
    port: &Port,
    state: &Arc<InputState>,
) -> Result<Input, Error> {
    match &core.platform {
        Platform::Services(platform) => {
            services::open_input(core, platform, port, state).map(Input::Services)
        }
        Platform::WinMm(platform) => {
            winmm::open_input(core, platform, port, state).map(Input::WinMm)
        }
    }
}

pub(crate) fn open_output(
    core: &Arc<Core>,
    port: &Port,
    state: &Arc<OutputState>,
) -> Result<Output, Error> {
    match &core.platform {
        Platform::Services(platform) => {
            services::open_output(core, platform, port, state).map(Output::Services)
        }
        Platform::WinMm(platform) => {
            winmm::open_output(core, platform, port, state).map(Output::WinMm)
        }
    }
}

/// Neither Windows backend has an API to publish a virtual Endpoint with.
///
/// # Errors
///
/// [`Error::Unsupported`], naming the backend.
pub(crate) fn publish(
    core: &Arc<Core>,
    _main: MainThreadMarker,
    _endpoint: &Endpoint,
) -> Result<EndpointClient, Error> {
    Err(Error::Unsupported(match &core.platform {
        Platform::Services(_) => "Windows MIDI Services has no virtual Endpoint API here",
        Platform::WinMm(_) => "WinMM has no virtual endpoints",
    }))
}

#[cfg(test)]
mod tests;
