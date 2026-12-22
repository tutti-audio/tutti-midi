//! What the handles share with the thread, and the thread's start.

use std::sync::Arc;
use std::thread::Thread;

use thread_priority::{ThreadPriority, set_current_thread_priority};
use tutti_rt_lock::Mutex;

use super::input::open_input;
use super::output::{ThreadOutput, open_output};
use super::ports::Lister;
use super::thread;
use crate::custom::{
    ClientInterface, Context, InputHandle, Listing, OpenInput, OpenOutput, OutputHandle,
    SpawnedThread,
};
use crate::{Capabilities, Error, PortId};

/// The name of the thread this crate starts.
const THREAD_NAME: &str = "tutti-midi-os";

/// The WinMM backend: the ports and the thread.
#[derive(Debug)]
pub(crate) struct WinMm {
    shared: Shared,
    context: Context,
    thread: SpawnedThread,
}

impl ClientInterface for WinMm {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        let OpenInput { port, sink } = request;
        open_input(&self.shared, &self.context, port, sink).map(Into::into)
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        let OpenOutput { port, sink } = request;
        open_output(&self.shared, &self.context, port, sink).map(Into::into)
    }

    fn capabilities(&self) -> Capabilities {
        // MIDI 1.0 bytes, packed into UMP: no MIDI 2.0 and no Endpoint record, and System Exclusive
        // messages are assembled up to `sysex_capacity`.
        Capabilities::new().with_sysex(true).with_byte_stream(true)
    }

    /// Wakes the thread, which sees the close, and waits for it to end.
    fn close(&self) -> Result<(), Error> {
        self.shared.wake();
        self.thread.join()
    }
}

impl Drop for WinMm {
    /// Wakes the thread before the field that joins it drops.
    fn drop(&mut self) {
        self.shared.wake();
    }
}

/// What the client's handles and its thread share.
#[derive(Clone, Debug)]
pub(super) struct Shared(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    /// The thread, once it runs. It puts itself here before it looks at anything, so a wake that
    /// finds none was for something the thread has yet to look at.
    running: Mutex<Option<Thread>>,
    /// The outputs handed to the thread and not yet taken, and whether the thread has ended.
    pending: Mutex<Pending>,
    /// The ports, as the last look found them. A look is made one at a time.
    lister: Mutex<Lister>,
}

#[derive(Debug, Default)]
struct Pending {
    outputs: Vec<ThreadOutput>,
    ended: bool,
}

impl Shared {
    /// Ends the thread's wait, so it looks at what changed.
    pub(super) fn wake(&self) {
        if let Some(thread) = &*self.0.running.lock() {
            thread.unpark();
        }
    }

    /// Notes the thread that [`wake`](Self::wake) wakes.
    fn set_running(&self, thread: Thread) {
        *self.0.running.lock() = Some(thread);
    }

    /// Hands `output` to the thread, which the caller then wakes to take it. If the thread has ended, the output
    /// comes back: nothing would ever take it.
    pub(super) fn add_output(&self, output: ThreadOutput) -> Result<(), Box<ThreadOutput>> {
        {
            let mut pending = self.0.pending.lock();
            if pending.ended {
                return Err(Box::new(output));
            }
            pending.outputs.push(output);
        }
        Ok(())
    }

    /// The outputs handed to the thread since it last asked.
    pub(super) fn take_outputs(&self) -> Vec<ThreadOutput> {
        let mut pending = self.0.pending.lock();
        if pending.outputs.is_empty() {
            return Vec::new();
        }
        std::mem::take(&mut pending.outputs)
    }

    /// The thread is ending: returns the outputs it was not yet given, and takes no more.
    pub(super) fn end_pending(&self) -> Vec<ThreadOutput> {
        let mut pending = self.0.pending.lock();
        pending.ended = true;
        std::mem::take(&mut pending.outputs)
    }

    /// Looks at winmm's ports and makes them the client's list, which calls the hook if it
    /// queued an event. The look and the update are one step ([`Context::list_with`]), so the
    /// thread's look and a retried open's are applied in the order they were made, and no lock of
    /// this backend is taken while the hook runs.
    pub(super) fn look(&self, context: &Context) {
        context.list_with(|| Listing::new(self.0.lister.lock().look()));
    }

    /// The binding's input port `port` names, as the last look found it.
    pub(super) fn input_port(&self, port: PortId) -> Option<tutti_winmm::InputPort> {
        self.0.lister.lock().input(port)
    }

    /// The binding's output port `port` names, as the last look found it.
    pub(super) fn output_port(&self, port: PortId) -> Option<tutti_winmm::OutputPort> {
        self.0.lister.lock().output(port)
    }
}

/// Starts the thread: it asks for the highest priority
/// the system will give (best effort), lists the ports every `list_interval`, owns every output
/// and sends what they hold when it is due.
///
/// # Errors
///
/// [`Error::Thread`] if the operating system refuses the thread.
pub(crate) fn open(context: Context) -> Result<Arc<dyn ClientInterface>, Error> {
    let shared = Shared(Arc::new(Inner {
        running: Mutex::new(None),
        pending: Mutex::new(Pending::default()),
        lister: Mutex::new(Lister::new()),
    }));
    let thread = {
        let (thread_context, shared) = (context.clone(), shared.clone());
        let body = move |_stop| {
            // The thread sends on time: a refusal (no permission to raise) leaves it at normal
            // priority.
            let _ = set_current_thread_priority(ThreadPriority::Max);
            shared.set_running(std::thread::current());
            thread::run(&thread_context, &shared);
            Ok(())
        };
        context.spawn(THREAD_NAME, body)
    }?;
    Ok(Arc::new(WinMm {
        shared,
        context,
        thread,
    }))
}
