//! The client's thread: it has the process thread make the client, then lists the ports whenever
//! Core MIDI says they changed.

use std::sync::Arc;

use tutti_core_midi::Client;
use tutti_rt_lock::{Condvar, Mutex};

use super::client::start_error;
use super::listing;
use super::process;
use crate::Error;
use crate::custom::Context;

/// What the thread, the process thread and the handles share.
#[derive(Debug, Default)]
pub(super) struct Shared {
    /// What the thread is woken for.
    wake: Mutex<Wake>,
    changed: Condvar,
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
    pub(super) fn mark_changed(&self) {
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
}

/// The thread's body: the start of the client, then a listing for each change, until the client
/// closes.
///
/// # Errors
///
/// What ends the client: a start that failed or timed out.
pub(super) fn run(context: &Context, shared: &Arc<Shared>) -> Result<(), Error> {
    if process::client().is_none() {
        start(context)?;
    }
    context.list_with(listing::list_ports);
    while shared.wait() {
        context.list_with(listing::list_ports);
    }
    Ok(())
}

/// Has the process thread make the client, once, and waits for it for at most the start timeout.
///
/// # Errors
///
/// [`Error::TimedOut`] past the bound, [`Error::ResourceBusy`] if another user of the binding made
/// the client, and what [`start_error`] gives for a failed call.
fn start(context: &Context) -> Result<Client, Error> {
    let settings = context.settings();
    match process::new_client(&settings.name, settings.start_timeout) {
        Some(made) => made.map_err(start_error),
        None => Err(Error::timed_out("the Core MIDI client to be made")),
    }
}
