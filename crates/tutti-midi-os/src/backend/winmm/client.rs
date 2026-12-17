//! What the handles share with the thread, and the thread's start.

use std::sync::Arc;

use thread_priority::{ThreadPriority, set_current_thread_priority};
use tutti_rt_lock::Mutex;
use tutti_winmm::{TimerWaker, waitable_timer};

use super::error::os;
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

/// The WinMM backend: the ports, the timer the thread waits on and the thread.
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
    ///
    /// # Errors
    ///
    /// The failed wake, which becomes the client's error: the thread then ends at its next turn,
    /// at most a `list_interval` later.
    fn close(&self) -> Result<(), Error> {
        let woken = self.shared.wake();
        let joined = self.thread.join();
        woken.and(joined)
    }
}

impl Drop for WinMm {
    /// Wakes the thread before the field that joins it drops.
    fn drop(&mut self) {
        let _ = self.shared.wake();
    }
}

/// What the client's handles and its thread share.
#[derive(Clone, Debug)]
pub(super) struct Shared(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    /// Ends the thread's wait.
    waker: TimerWaker,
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
    ///
    /// # Errors
    ///
    /// [`Error::Os`] if the timer's event could not be set: the thread then looks at its next turn,
    /// at most a `list_interval` later.
    pub(super) fn wake(&self) -> Result<(), Error> {
        self.0.waker.wake().map_err(os)
    }

    /// Wakes the thread for what a handle did. A wake that fails ends the client with its error:
    /// the thread would not see what the handle did for as long as the interval, and a timer that
    /// cannot be set is not one the client can send by.
    pub(super) fn wake_or_fail(&self, context: &Context) {
        if let Err(error) = self.wake() {
            context.fail(error);
        }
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

/// Makes the timer the thread waits on, and starts the thread: it asks for the highest priority
/// the system will give (best effort), lists the ports every `list_interval`, owns every output
/// and sends what they hold when it is due.
///
/// # Errors
///
/// [`Error::Os`] where winmm's timer could not be made, and [`Error::Thread`] if the operating
/// system refuses the thread.
pub(crate) fn open(context: Context) -> Result<Arc<dyn ClientInterface>, Error> {
    let (waker, waiter) = waitable_timer().map_err(os)?;
    let shared = Shared(Arc::new(Inner {
        waker,
        pending: Mutex::new(Pending::default()),
        lister: Mutex::new(Lister::new()),
    }));
    let thread = {
        let (thread_context, shared) = (context.clone(), shared.clone());
        let body = move |_stop| {
            // The thread sends on time: a refusal (no permission to raise) leaves it at normal
            // priority.
            let _ = set_current_thread_priority(ThreadPriority::Max);
            thread::run(&thread_context, &shared, waiter)
        };
        context.spawn(THREAD_NAME, body)
    }?;
    Ok(Arc::new(WinMm {
        shared,
        context,
        thread,
    }))
}
