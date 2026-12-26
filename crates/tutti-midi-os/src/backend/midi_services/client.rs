//! The session and the endpoint monitor.

use std::sync::{Arc, OnceLock};

use tutti_midi_services::{
    EndpointDeviceMonitor, MidiEndpointDeviceInformationFilters, Operation, Session,
    TimestampFrequency, ensure_service_available,
};
use tutti_rt_lock::Mutex;
use tutti_rt_panic::catch;

use super::error::os_error;
use super::input::open_input;
use super::listing::Listing;
use super::output::open_output;
use super::start::{Progress, Start};
use crate::backend::THREAD_NAME;
use crate::custom::{
    ClientInterface, Context, InputHandle, OpenInput, OpenOutput, OutputHandle, SpawnedThread,
};
use crate::one_shot::OneShot;
use crate::{Capabilities, Error};

/// The Windows MIDI MidiServices backend: the session, the endpoint monitor and the two threads of
/// the start.
#[derive(Debug)]
pub(crate) struct MidiServices {
    shared: Shared,
    context: Context,
    /// Starts the service, which waits for the Service Control Manager.
    start: SpawnedThread,
    /// Waits for the start, for the bound.
    wait: SpawnedThread,
}

impl ClientInterface for MidiServices {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        let OpenInput { port, sink } = request;
        open_input(&self.shared, port, sink).map(Into::into)
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        let OpenOutput { port, sink } = request;
        open_output(&self.shared, &self.context, port, sink).map(Into::into)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::new()
            .with_midi2(true)
            .with_endpoint_info(true)
            .with_sysex(true)
    }

    /// Stops the monitor and ends the wait of a start, then waits for each thread, for at most the
    /// close timeout.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if a thread has not ended at the bound. A start that is still inside the
    /// system's call, which cannot be cancelled, is then left on its thread, which ends when the
    /// call returns.
    fn close(&self) -> Result<(), Error> {
        self.shared.stop();
        let waited = self.wait.join();
        waited.and(self.start.join())
    }
}

impl Drop for MidiServices {
    /// Ends the wait of a start, so the field that joins the thread does not wait out the bound.
    fn drop(&mut self) {
        self.shared.stop();
    }
}

/// What the client shares with its handles: the session once the service is started, and the
/// monitor while the client is open.
#[derive(Clone, Debug)]
pub(crate) struct Shared(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    /// Set by the start thread, before the first listing is complete.
    started: OnceLock<Started>,
    monitor: Mutex<Option<EndpointDeviceMonitor>>,
    /// What the start thread reports to the client's thread: that the service is started, or why
    /// it is not. The close reports `Closed` to end the wait.
    reported: OneShot<Result<(), Error>>,
}

/// The session, and the frequency of the service's clock.
#[derive(Debug)]
pub(super) struct Started {
    pub(super) session: Arc<Session>,
    pub(super) frequency: TimestampFrequency,
}

impl Shared {
    /// The session the connections are made from and the clock's frequency, once the service is
    /// started: before that no port is listed, so none is opened.
    pub(super) fn started(&self) -> Result<&Started, Error> {
        self.0.started.get().ok_or(Error::NotReady)
    }

    /// Called when the client closes: stops the monitor, so no change is delivered after it (a
    /// change being handled finishes), and ends the wait of a start that has not reported.
    pub(super) fn stop(&self) {
        self.0.reported.set(Err(Error::Closed));
        let monitor = self.0.monitor.lock().take();
        drop(monitor);
    }
}

/// Opens the backend. Nothing is asked of the service here, so this returns at once: the start,
/// which can wait for the service, is on the threads it starts.
///
/// - The start thread (`tutti-midi-os start`) starts the service if it is stopped, which waits for
///   the Service Control Manager and cannot be cancelled, makes the session, and starts the
///   endpoint monitor, which reports every endpoint present and then that the first pass is done:
///   that is [`Event::Ready`](crate::Event::Ready).
/// - The thread the client owns (`tutti-midi-os`) waits for the start for
///   [`Builder::start_timeout`](crate::Builder::start_timeout). A start that fails, or is not done
///   by then, ends the client (`error()` and the hook). The client's close joins both threads, each
///   for at most [`Builder::close_timeout`](crate::Builder::close_timeout): a start that is still
///   in its call by then is left on its thread, and the close reports [`Error::TimedOut`].
///
/// # Errors
///
/// [`Error::Thread`] if the operating system refuses a thread.
pub(crate) fn open(context: Context) -> Result<Arc<dyn ClientInterface>, Error> {
    let shared = Shared(Arc::new(Inner {
        started: OnceLock::new(),
        monitor: Mutex::new(None),
        reported: OneShot::default(),
    }));
    let start = Start::new(web_time::Instant::now(), context.settings().start_timeout);
    let worker = {
        let (thread_context, shared) = (context.clone(), shared.clone());
        let body = move |_stop| {
            let result = catch_panic(|| start_service(&thread_context, &shared));
            shared.0.reported.set(result);
            Ok(())
        };
        context.spawn(&format!("{THREAD_NAME} start"), body)
    }?;
    let wait = {
        let (thread_context, shared) = (context.clone(), shared.clone());
        let body = move |_stop| {
            wait_for_start(&thread_context, &shared, start);
            Ok(())
        };
        context.spawn(THREAD_NAME, body)
    };
    // A thread that cannot be made ends the one that was: the wait is released first, since
    // dropping a `Thread` joins it.
    let wait = match wait {
        Ok(wait) => wait,
        Err(error) => {
            shared.stop();
            return Err(error);
        }
    };
    Ok(Arc::new(MidiServices {
        shared,
        context,
        start: worker,
        wait,
    }))
}

/// Waits for the start, and ends the client if it fails or is late.
fn wait_for_start(context: &Context, shared: &Shared, start: Start) {
    let mut waited = start.progress(web_time::Instant::now(), None);
    loop {
        let Progress::Waiting(left) = waited else {
            break;
        };
        let reported = shared.0.reported.wait(left);
        waited = start.progress(web_time::Instant::now(), reported.as_ref());
        if reported.is_some() {
            break;
        }
    }
    match waited {
        // The client was closed while it waited: that is no failure of the start.
        Progress::Failed(Error::Closed) | Progress::Ready | Progress::Waiting(_) => {}
        Progress::Failed(error) => context.fail(error),
        Progress::TimedOut => context.fail(Error::timed_out("the Windows MIDI service to start")),
    }
}

/// Runs the start, which a panic does not take down unseen: it is reported as [`Error::Panicked`]
/// at once, not left for the bound to end as a time out.
fn catch_panic(start: impl FnOnce() -> Result<(), Error>) -> Result<(), Error> {
    catch(start).unwrap_or(Err(Error::Panicked))
}

/// The start itself: the service, the session and the monitor.
fn start_service(context: &Context, shared: &Shared) -> Result<(), Error> {
    ensure_service_available()
        .map_err(|error| os_error(Operation::EnsureServiceAvailable, error))?;
    let session = Session::create(&context.settings().name)
        .map_err(|error| os_error(Operation::MidiSessionCreate, error))?;
    let frequency = session.timestamp_frequency();
    let _ = shared.0.started.set(Started {
        session: Arc::new(session),
        frequency,
    });
    let mut listing = Listing::new(context.clone());
    let monitor = EndpointDeviceMonitor::start(
        MidiEndpointDeviceInformationFilters::AllStandardEndpoints,
        move |change| listing.deliver(change),
    )
    .map_err(|error| os_error(Operation::Start, error))?;
    *shared.0.monitor.lock() = Some(monitor);
    // A client that closed while the call was in progress let go of nothing: the monitor is let go
    // of here.
    if context.is_closed() {
        let monitor = shared.0.monitor.lock().take();
        drop(monitor);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
