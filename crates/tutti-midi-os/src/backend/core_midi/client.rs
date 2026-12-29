//! The backend: the client of this crate over the process's Core MIDI client.

use std::sync::Arc;
use tutti_rt_lock::Mutex;

use super::input::open_input as connect_input;
use super::output::open_output as connect_output;
use super::process::{self, Claim};
use super::thread::{self, Shared};
use super::virtual_endpoint::publish;
use crate::backend::THREAD_NAME;
use crate::custom::{
    ClientInterface, Context, InputHandle, OpenInput, OpenOutput, OutputHandle, Publish,
    SpawnedThread, VirtualEndpointHandle,
};
use crate::{Capabilities, Error, Unavailable};

/// The Core MIDI backend: the thread that owns the client's start and its run loop.
#[derive(Debug)]
pub(crate) struct CoreMidi {
    shared: Arc<Shared>,
    context: Context,
    thread: SpawnedThread,
    /// Let go of by `close` once the thread has ended, or by the drop after the thread is joined:
    /// the process's client is then free for the next `open`. A client whose start failed keeps it
    /// until then.
    claim: Mutex<Option<Claim>>,
}

impl ClientInterface for CoreMidi {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        let OpenInput { port, sink } = request;
        let client = process::client().ok_or(Error::NotReady)?;
        connect_input(client, &self.context, port, sink).map(Into::into)
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        let OpenOutput { port, sink } = request;
        let client = process::client().ok_or(Error::NotReady)?;
        connect_output(client, &self.context, port, sink).map(Into::into)
    }

    /// Publishes a UMP Endpoint on the main thread. See the module's docs.
    fn publish(&self, request: Publish<'_>) -> Result<VirtualEndpointHandle, Error> {
        publish(&self.context, request)
    }

    /// Core MIDI speaks MIDI 2.0 (an event list is UMP) and carries System Exclusive messages as
    /// UMP; it reports UMP Endpoints and publishes one.
    fn capabilities(&self) -> Capabilities {
        Capabilities::new()
            .with_midi2(true)
            .with_endpoint_info(true)
            .with_sysex(true)
            .with_virtual_endpoint(true)
    }

    /// Wakes the thread to end and joins it, for at most the close timeout. The process's own
    /// thread, which runs the client's loop, stays.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if the thread has not ended at the bound.
    fn close(&self) -> Result<(), Error> {
        self.shared.close();
        let joined = self.thread.join();
        // The claim is let go of once the thread has ended: after a join that timed out the thread may
        // still be making the client, and the next `open` must not share it. Dropping the client lets go
        // of it after the thread is joined, whatever the join gave.
        if joined.is_ok() {
            drop(self.claim.lock().take());
        }
        joined
    }
}

impl Drop for CoreMidi {
    /// Wakes the thread, so the field that joins it can end.
    fn drop(&mut self) {
        self.shared.close();
    }
}

/// Opens the backend. It returns at once: the client's start, which can wait for the server, is on
/// the thread it starts.
///
/// # Errors
///
/// [`Error::ResourceBusy`] if a client of this crate is open, and [`Error::Thread`] if the
/// operating system refuses the client's thread or the process's.
pub(crate) fn open(context: Context) -> Result<Arc<dyn ClientInterface>, Error> {
    let shared = Arc::new(Shared::default());
    let claim = process::claim(&shared)?;
    let thread = {
        let (thread_context, thread_shared) = (context.clone(), Arc::clone(&shared));
        context.spawn(THREAD_NAME, move |_| {
            thread::run(&thread_context, &thread_shared)
        })
    }?;
    Ok(Arc::new(CoreMidi {
        shared,
        context,
        thread,
        claim: Mutex::new(Some(claim)),
    }))
}

/// A failed call of Core MIDI as this crate's error: the function named, its status, and the
/// binding's error as the source.
pub(super) fn os_error(error: tutti_core_midi::Error) -> Error {
    let call = error
        .operation()
        .map_or("Core MIDI", tutti_core_midi::Operation::name);
    Error::from_os_call(call, error.raw_os_error(), error)
}

/// A failed making of the process's client as this crate's error.
pub(super) fn start_error(error: tutti_core_midi::Error) -> Error {
    match error {
        tutti_core_midi::Error::ClientExists => Error::ResourceBusy,
        error if error.is_server_gone() => Error::Unavailable(Unavailable::ServiceExited),
        error => os_error(error),
    }
}

#[cfg(test)]
mod tests {
    use tutti_core_midi::Operation;

    use super::*;

    /// -304 is the status of a connection to a server that exits, and -10839 is the header's
    /// `kMIDIServerStartErr`.
    #[test]
    fn a_failed_start_says_what_the_program_can_do() {
        let failed = |code| {
            let operation = Operation::MIDIClientCreate;
            start_error(tutti_core_midi::Error::Os { operation, code })
        };
        assert!(matches!(
            failed(-304),
            Error::Unavailable(Unavailable::ServiceExited)
        ));
        assert!(matches!(
            failed(-10839),
            Error::Os {
                call: "MIDIClientCreate",
                code: Some(-10839),
                ..
            }
        ));
        assert!(matches!(
            start_error(tutti_core_midi::Error::ClientExists),
            Error::ResourceBusy
        ));
    }
}
