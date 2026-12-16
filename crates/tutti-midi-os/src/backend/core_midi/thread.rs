//! The client's thread: it has the process thread make the client, then lists the ports whenever
//! Core MIDI says they changed.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Weak};

use tutti_core_midi::Client;
use tutti_rt_lock::{Condvar, Mutex};
use web_time::Instant;

use super::backoff::{AfterFailure, Backoff, Step};
use super::client::os_error;
use super::input::ConnectedInput;
use super::listing;
use super::process;
use crate::Error;
use crate::custom::{Context, Stop};

/// What the thread, the process thread and the handles share.
#[derive(Debug, Default)]
pub(super) struct Shared {
    /// What the thread is woken for.
    wake: Mutex<Wake>,
    changed: Condvar,
    /// Whether Core MIDI reports UMP Endpoints (macOS 15 and later).
    pub(super) endpoint_info: AtomicBool,
    /// The open inputs, whose losses the thread reports.
    inputs: Mutex<Vec<Weak<ConnectedInput>>>,
}

#[derive(Debug, Default)]
struct Wake {
    /// The ports changed since the thread last listed them.
    dirty: bool,
    /// The client is closing.
    closing: bool,
}

impl Shared {
    /// Notes that the ports changed, and wakes the thread to list them.
    pub(super) fn changed(&self) {
        self.wake.lock().dirty = true;
        self.changed.notify_all();
    }

    /// Wakes the thread to end.
    pub(super) fn close(&self) {
        self.wake.lock().closing = true;
        self.changed.notify_all();
    }

    /// Waits until the ports changed (true) or the client is closing (false).
    fn wait(&self) -> bool {
        let mut wake = self
            .changed
            .wait_while(self.wake.lock(), |wake| !wake.dirty && !wake.closing);
        if wake.closing {
            return false;
        }
        wake.dirty = false;
        true
    }

    /// Notes an input, whose losses the thread reports.
    pub(super) fn add_input(&self, input: &Arc<ConnectedInput>) {
        let mut inputs = self.inputs.lock();
        inputs.retain(|input| input.strong_count() > 0);
        inputs.push(Arc::downgrade(input));
    }

    /// Reports the losses and the failure of every open input to its sink.
    fn report_inputs(&self) {
        let inputs: Vec<_> = self
            .inputs
            .lock()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        for input in inputs {
            input.report();
        }
    }
}

/// The thread's body: the start of the client, then a listing for each change, until the client closes.
///
/// # Errors
///
/// What ends the client: a start that failed or timed out.
pub(super) fn run(context: &Context, shared: &Arc<Shared>, stop: &Stop) -> Result<(), Error> {
    if process::client().is_none() {
        start(context, stop)?;
    }
    list(context, shared);
    while shared.wait() {
        list(context, shared);
    }
    shared.report_inputs();
    Ok(())
}

/// Lists the ports into the client's list, and reports the inputs.
fn list(context: &Context, shared: &Shared) {
    context.list_with(|| listing::look(shared));
    shared.report_inputs();
}

/// Has the process thread make the client, retrying while the server is not up, for the start timeout.
///
/// # Errors
///
/// [`Error::TimedOut`] past the bound, [`Error::ResourceBusy`] if another user of the binding made
/// the client, and [`Error::Closed`] if the client closed meanwhile.
fn start(context: &Context, stop: &Stop) -> Result<Client, Error> {
    let settings = context.settings();
    let mut backoff = Backoff::new(
        Instant::now(),
        settings.start_timeout,
        process::last_timeout(),
    );
    loop {
        let now = Instant::now();
        match backoff.step(now) {
            Step::TimedOut => {
                if backoff.made_a_window() {
                    process::record_timeout(now);
                }
                return Err(Error::timed_out("the Core MIDI server to start"));
            }
            Step::Wait => {
                if stop.wait_timeout(backoff.deadline().saturating_duration_since(now)) {
                    return Err(Error::Closed);
                }
            }
            Step::Attempt => {
                // The attempt is one call of `MIDIClientCreate`: a thread that does not answer within
                // the bound has the start time out.
                let attempt = process::make(&settings.name, settings.start_timeout)
                    .ok_or_else(|| Error::timed_out("the Core MIDI client to be made"))?;
                match attempt {
                    Ok(client) => return Ok(client),
                    Err(tutti_core_midi::Error::ClientExists) => return Err(Error::ResourceBusy),
                    Err(error) => {
                        if backoff.failed(error.raw_os_error(), now) == AfterFailure::Fail {
                            return Err(os_error(error));
                        }
                    }
                }
            }
        }
    }
}
