//! A Windows backend whose cargo feature is off: it has no value, so the one dispatcher over the
//! two backends compiles with either of them, and [`open`](super::windows::open) refuses it by name
//! before anything of it is made.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;
use std::thread::JoinHandle;

use tutti_ump::{Instant, Ump};

use crate::Error;
use crate::Port;
use crate::builder::Settings;
use crate::core::Core;
use crate::input_state::InputState;
use crate::output_state::OutputState;

/// What the client shares with its handles: nothing, since no client is made.
#[derive(Clone, Debug)]
pub(crate) struct Platform(Infallible);

impl Platform {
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

pub(crate) fn open(_settings: &Settings) -> Result<(Platform, ThreadState), Error> {
    Err(Error::Unsupported("this backend is not built"))
}

pub(crate) fn spawn(_core: Arc<Core>, parts: ThreadState) -> Result<Option<JoinHandle<()>>, Error> {
    match parts.0 {}
}

pub(crate) fn open_input(
    _core: &Arc<Core>,
    platform: &Platform,
    _port: &Port,
    _state: &Arc<InputState>,
) -> Result<Input, Error> {
    match platform.0 {}
}

pub(crate) fn open_output(
    _core: &Arc<Core>,
    platform: &Platform,
    _port: &Port,
    _state: &Arc<OutputState>,
) -> Result<Output, Error> {
    match platform.0 {}
}
