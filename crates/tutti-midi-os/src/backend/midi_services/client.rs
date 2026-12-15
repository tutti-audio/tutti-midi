//! The session and the endpoint watcher.

use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;

use tutti_midi_services::{
    EndpointDeviceWatcher, MidiEndpointDeviceInformationFilters, Operation, Session,
    TimestampFrequency, ensure_service_available,
};
use tutti_rt_lock::Mutex;
use tutti_rt_panic::{Fuse, Fused};

use super::error::map;
use super::listing::Listing;
use super::start::{Progress, Start};
use crate::Error;
use crate::builder::Settings;
use crate::core::Core;
use crate::latch::Latch;

/// What the client shares with its handles: the session once the service is started, and the
/// watcher while the client is open.
#[derive(Clone, Debug)]
pub(crate) struct Platform(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    /// Set by the start thread, before the first listing is complete.
    started: OnceLock<Started>,
    watcher: Mutex<Option<EndpointDeviceWatcher>>,
    /// What the start thread reports to the client's thread: that the service is started, or why
    /// it is not. The close reports `Closed` to end the wait.
    reported: Latch<Result<(), Error>>,
}

/// The session, and the frequency of the service's clock.
#[derive(Debug)]
pub(super) struct Started {
    pub(super) session: Arc<Session>,
    pub(super) frequency: TimestampFrequency,
}

/// What [`spawn`] starts from: this backend's threads are those of its start, so it is the
/// platform.
#[derive(Debug)]
pub(crate) struct ThreadState(Platform);

impl Platform {
    /// The session the connections are made from and the clock's frequency, once the service is
    /// started: before that no port is listed, so none is opened.
    pub(super) fn started(&self) -> Result<&Started, Error> {
        self.0.started.get().ok_or(Error::NotReady)
    }

    /// Called when the client closes: stops the watcher, so no change is delivered after it (a
    /// change being handled finishes), and ends the wait of a start that has not reported.
    pub(crate) fn close(&self) -> Result<(), Error> {
        self.0.reported.set(Err(Error::Closed));
        let watcher = self.0.watcher.lock().take();
        drop(watcher);
        Ok(())
    }
}

/// Makes the platform. Nothing is asked of the service here, so this returns at once: the start,
/// which can wait for the service, is [`spawn`]'s thread.
///
/// # Errors
///
/// None.
pub(crate) fn open(_settings: &Settings) -> Result<(Platform, ThreadState), Error> {
    let platform = Platform(Arc::new(Shared {
        started: OnceLock::new(),
        watcher: Mutex::new(None),
        reported: Latch::default(),
    }));
    Ok((platform.clone(), ThreadState(platform)))
}

/// Starts the service on a thread of its own, and one that watches it for its bound.
///
/// - The start thread (`tutti-midi-os start`) starts the service if it is stopped, which waits for
///   the Service Control Manager and cannot be cancelled, makes the session, and starts the endpoint
///   watcher, which reports every endpoint present and then that the first pass is done: that is
///   [`Event::Ready`](crate::Event::Ready).
/// - The thread the client owns (`tutti-midi-os`) waits for the start for
///   [`Builder::start_timeout`](crate::Builder::start_timeout). A start that fails, or is not done
///   by then, ends the client (`error()` and the hook). It joins the start thread before it ends, so
///   the client's close and drop wait for a start that is still in its call, which Windows ends.
///
/// # Errors
///
/// [`Error::Thread`] if the operating system refuses a thread.
pub(crate) fn spawn(core: Arc<Core>, parts: ThreadState) -> Result<Option<JoinHandle<()>>, Error> {
    let platform = parts.0;
    let start = Start::new(web_time::Instant::now(), core.settings.start_timeout);
    let worker = {
        let (core, platform) = (Arc::clone(&core), platform.clone());
        std::thread::Builder::new()
            .name(format!("{THREAD_NAME} start"))
            .spawn(move || {
                let result = contained(|| start_service(&core, &platform));
                platform.0.reported.set(result);
            })
            .map_err(|error| Error::Thread(Arc::new(error)))?
    };
    std::thread::Builder::new()
        .name(THREAD_NAME.to_owned())
        .spawn(move || {
            core.run_thread(|| {
                wait_for(&core, &platform, start);
                // The start thread is joined however the wait ended: the close that follows waits
                // for a start that is still in its call.
                let _ = worker.join();
                Ok(())
            });
        })
        .map(Some)
        .map_err(|error| Error::Thread(Arc::new(error)))
}

/// The name of the thread this crate starts.
const THREAD_NAME: &str = "tutti-midi-os";

/// Waits for the start, and ends the client if it fails or is late.
fn wait_for(core: &Core, platform: &Platform, start: Start) {
    let mut waited = start.progress(web_time::Instant::now(), None);
    loop {
        let Progress::Waiting(left) = waited else {
            break;
        };
        let reported = platform.0.reported.wait(left);
        waited = start.progress(web_time::Instant::now(), reported.as_ref());
        if reported.is_some() {
            break;
        }
    }
    match waited {
        // The client was closed while it waited: that is no failure of the start.
        Progress::Failed(Error::Closed) | Progress::Ready | Progress::Waiting(_) => {}
        Progress::Failed(error) => core.fail(error),
        Progress::TimedOut => core.fail(Error::timed_out("the Windows MIDI service to start")),
    }
}

/// Runs the start, which a panic does not take down unseen: it is reported as [`Error::Panicked`] at
/// once, not left for the bound to end as a time out.
fn contained(start: impl FnOnce() -> Result<(), Error>) -> Result<(), Error> {
    match Fuse::new().run(start) {
        Fused::Ran(result) => result,
        Fused::Panicked | Fused::Skipped => Err(Error::Panicked),
    }
}

/// The start itself: the service, the session and the watcher.
fn start_service(core: &Arc<Core>, platform: &Platform) -> Result<(), Error> {
    ensure_service_available().map_err(|error| map(Operation::EnsureServiceAvailable, error))?;
    let session = Session::create(&core.settings.name)
        .map_err(|error| map(Operation::MidiSessionCreate, error))?;
    let frequency = session.timestamp_frequency();
    let _ = platform.0.started.set(Started {
        session: Arc::new(session),
        frequency,
    });
    let mut listing = Listing::new(Arc::downgrade(core));
    let watcher = EndpointDeviceWatcher::start(
        MidiEndpointDeviceInformationFilters::AllStandardEndpoints,
        move |change| listing.deliver(change),
    )
    .map_err(|error| map(Operation::Start, error))?;
    *platform.0.watcher.lock() = Some(watcher);
    // A client that closed while the call was in progress let go of nothing: the watcher is let go
    // of here.
    if core.is_closed() {
        let watcher = platform.0.watcher.lock().take();
        drop(watcher);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
