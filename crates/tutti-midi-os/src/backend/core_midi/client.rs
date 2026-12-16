//! The backend: the client of this crate over the process's Core MIDI client.

use std::sync::Arc;
use tutti_rt_lock::Mutex;

use super::input::open_input as connect_input;
use super::output::open_output as connect_output;
use super::process::{self, Claim};
use super::publish::publish;
use super::thread::{self, Shared};
use crate::custom::{
    ClientInterface, Context, InputHandle, OpenInput, OpenOutput, OutputHandle, Publish,
    SpawnedThread, VirtualEndpointHandle,
};
use crate::{Capabilities, Error};

/// The name of the thread this crate starts.
const THREAD_NAME: &str = "tutti-midi-os";

/// The Core MIDI backend: the thread that owns the client's start and its run loop.
#[derive(Debug)]
pub(crate) struct CoreMidi {
    shared: Arc<Shared>,
    context: Context,
    thread: SpawnedThread,
    /// Let go of by `close` once the thread has ended, or by the drop after the thread is joined: the
    /// process's client is then free for the next `open`. A client whose start failed keeps it until
    /// then.
    claim: Mutex<Option<Claim>>,
}

impl ClientInterface for CoreMidi {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        let (port, sink) = request.into_parts();
        let client = process::client().ok_or(Error::NotReady)?;
        let (input, receiving) = connect_input(client, &self.context, port, sink)?;
        self.shared.add_input(&receiving);
        Ok(InputHandle::new(input))
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        let (port, sink) = request.into_parts();
        let client = process::client().ok_or(Error::NotReady)?;
        connect_output(client, &self.context, port, sink).map(OutputHandle::new)
    }

    /// Publishes a UMP Endpoint on the main thread. See the module's docs.
    fn publish(&self, request: Publish<'_>) -> Result<VirtualEndpointHandle, Error> {
        publish(&self.context, request)
    }

    /// Core MIDI speaks MIDI 2.0 (an event list is UMP) and carries System Exclusive messages as UMP;
    /// it reports UMP Endpoints, and publishes one, from macOS 15, which the first listing found out.
    fn capabilities(&self) -> Capabilities {
        Capabilities::new()
            .with_midi2(true)
            .with_endpoint_info(
                self.shared
                    .endpoint_info
                    .load(std::sync::atomic::Ordering::Acquire),
            )
            .with_sysex(true)
            .with_virtual_endpoint(
                self.shared
                    .endpoint_info
                    .load(std::sync::atomic::Ordering::Acquire),
            )
    }

    /// Wakes the thread to end and joins it, for at most the close timeout. The process's own thread,
    /// which runs the client's loop, stays.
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

/// Opens the backend. It returns at once: the client's start, which can wait for the server, is on the
/// thread it starts.
///
/// # Errors
///
/// [`Error::ResourceBusy`] if a client of this crate is open, and [`Error::Thread`] if the operating
/// system refuses the thread.
pub(crate) fn open(context: Context) -> Result<Arc<dyn ClientInterface>, Error> {
    let shared = Arc::new(Shared::default());
    let claim = process::claim(&shared)?;
    let thread = {
        let (thread_context, thread_shared) = (context.clone(), Arc::clone(&shared));
        context.spawn(THREAD_NAME, move |stop| {
            thread::run(&thread_context, &thread_shared, &stop)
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
    use tutti_core_midi::Error as Binding;
    use tutti_core_midi::Operation;
    let call = match &error {
        Binding::Os { operation, .. } | Binding::Objc { operation, .. } => match operation {
            Operation::MIDIClientCreate => "MIDIClientCreate",
            Operation::MIDIInputPortCreateWithProtocol => "MIDIInputPortCreateWithProtocol",
            Operation::MIDIPortConnectSource => "MIDIPortConnectSource",
            Operation::MIDIOutputPortCreate => "MIDIOutputPortCreate",
            Operation::MIDISendEventList => "MIDISendEventList",
            Operation::MIDIObjectFindByUniqueID => "MIDIObjectFindByUniqueID",
            Operation::MIDIFlushOutput => "MIDIFlushOutput",
            Operation::MachTimebaseInfo => "mach_timebase_info",
            // An operation the binding names after this one was written.
            _ => "Core MIDI",
        },
        _ => "Core MIDI",
    };
    Error::os(call, error.raw_os_error(), error)
}
