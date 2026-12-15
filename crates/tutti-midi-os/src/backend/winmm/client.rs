//! The platform the handles share with the thread, and the thread.

use std::sync::Arc;
use std::thread::JoinHandle;

use thread_priority::{ThreadPriority, set_current_thread_priority};
use tutti_rt_lock::Mutex;
use tutti_winmm::{TimerWaiter, TimerWaker, waitable_timer};

use super::error::os;
use super::output::ThreadOutput;
use super::ports::Lister;
use super::thread;
use crate::builder::Settings;
use crate::core::Core;
use crate::{Error, PortHandle};

/// The name of the thread this crate starts.
const THREAD_NAME: &str = "tutti-midi-os";

/// What the client's handles and its thread share.
#[derive(Clone, Debug)]
pub(crate) struct Platform(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    /// Ends the thread's wait.
    waker: TimerWaker,
    /// The outputs handed to the thread and not yet taken, and whether the thread has ended.
    handover: Mutex<Handover>,
    /// The ports, as the last look found them. A look is made one at a time.
    lister: Mutex<Lister>,
}

#[derive(Debug, Default)]
struct Handover {
    outputs: Vec<ThreadOutput>,
    ended: bool,
}

/// What the thread owns: the timer it waits on.
#[derive(Debug)]
pub(crate) struct ThreadState {
    platform: Platform,
    waiter: TimerWaiter,
}

impl Platform {
    /// Ends the thread's wait, so it looks at what changed.
    ///
    /// # Errors
    ///
    /// [`Error::Os`] if the timer's event could not be set: the thread then looks at its next turn,
    /// at most a `watch_interval` later.
    fn wake(&self) -> Result<(), Error> {
        self.0.waker.wake().map_err(os)
    }

    /// Wakes the thread for what a handle did. A wake that fails ends the client with its error:
    /// the thread would not see what the handle did for as long as the interval, and a timer that
    /// cannot be set is not one the client can send by.
    pub(super) fn wake_or_fail(&self, core: &Core) {
        if let Err(error) = self.wake() {
            core.fail(error);
        }
    }

    /// Called when the client closes: wakes the thread, which sees it.
    ///
    /// # Errors
    ///
    /// The failed wake, which [`Core::close`] makes the client's error.
    pub(crate) fn close(&self) -> Result<(), Error> {
        self.wake()
    }

    /// Hands `output` to the thread, which the caller then wakes to take it. If the thread has ended, the output
    /// comes back: nothing would ever take it.
    pub(super) fn give_output(&self, output: ThreadOutput) -> Result<(), Box<ThreadOutput>> {
        {
            let mut handover = self.0.handover.lock();
            if handover.ended {
                return Err(Box::new(output));
            }
            handover.outputs.push(output);
        }
        Ok(())
    }

    /// The outputs handed to the thread since it last asked.
    pub(super) fn take_outputs(&self) -> Vec<ThreadOutput> {
        let mut handover = self.0.handover.lock();
        if handover.outputs.is_empty() {
            return Vec::new();
        }
        std::mem::take(&mut handover.outputs)
    }

    /// The thread is ending: returns the outputs it was not yet given, and takes no more.
    pub(super) fn stop_handover(&self) -> Vec<ThreadOutput> {
        let mut handover = self.0.handover.lock();
        handover.ended = true;
        std::mem::take(&mut handover.outputs)
    }

    /// Looks at winmm's ports and makes them the client's list. Returns whether an event was
    /// queued, for which the caller calls the hook, with no lock held.
    pub(super) fn look(&self, core: &Core) -> bool {
        // Held across the listing, so two looks (the thread's and a retried open's) are applied in
        // the order they were made.
        let mut lister = self.0.lister.lock();
        let present = lister.look();
        core.list(present, |_| false)
    }

    /// The binding's input port `port` names, as the last look found it.
    pub(super) fn input_port(&self, port: PortHandle) -> Option<tutti_winmm::InputPort> {
        self.0.lister.lock().input(port)
    }

    /// The binding's output port `port` names, as the last look found it.
    pub(super) fn output_port(&self, port: PortHandle) -> Option<tutti_winmm::OutputPort> {
        self.0.lister.lock().output(port)
    }
}

/// Makes the timer the thread waits on.
///
/// # Errors
///
/// [`Error::Os`] where winmm's timer could not be made.
pub(crate) fn open(_settings: &Settings) -> Result<(Platform, ThreadState), Error> {
    let (waker, waiter) = waitable_timer().map_err(os)?;
    let platform = Platform(Arc::new(Shared {
        waker,
        handover: Mutex::new(Handover::default()),
        lister: Mutex::new(Lister::new()),
    }));
    Ok((platform.clone(), ThreadState { platform, waiter }))
}

/// Starts the thread: it asks for the highest priority the system will give (best effort), lists
/// the ports every `watch_interval`, owns every output and sends what they hold when it is due.
///
/// # Errors
///
/// [`Error::Thread`] if the operating system refuses the thread.
pub(crate) fn spawn(core: Arc<Core>, parts: ThreadState) -> Result<Option<JoinHandle<()>>, Error> {
    std::thread::Builder::new()
        .name(THREAD_NAME.to_owned())
        .spawn(move || {
            // The thread sends on time: a refusal (no permission to raise) leaves it at normal
            // priority.
            let _ = set_current_thread_priority(ThreadPriority::Max);
            core.run_thread(|| thread::run(&core, parts));
        })
        .map(Some)
        .map_err(|error| Error::Thread(Arc::new(error)))
}

impl ThreadState {
    pub(super) fn into_parts(self) -> (Platform, TimerWaiter) {
        (self.platform, self.waiter)
    }
}
