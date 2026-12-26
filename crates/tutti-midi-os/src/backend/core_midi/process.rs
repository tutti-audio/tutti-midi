//! What the process has of Core MIDI: its one client, the thread that made it, the claim on it, and
//! where its notifications go.
//!
//! Core MIDI delivers the notifications of the process's client to the run loop that was current
//! when the client was first made, and only while a thread runs that loop. Apple says not to
//! dispose the client. So one thread, named `tutti-midi-os`, makes the client and then runs its
//! loop for the rest of the process: it is started by the first `open` (an `open` whose thread the
//! system refuses reports it, and the next one tries again), sits idle while no
//! [`Client`](crate::Client) is open, and is never joined. Its notifications reach whichever client
//! of this crate is open now.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use tutti_core_midi::{Client, Notification, RunLoop};
use tutti_rt_lock::{Condvar, Mutex};
use web_time::Instant;

use super::thread::Shared;
use crate::Error;
use crate::one_shot::OneShot;
use crate::process_thread::ProcessThread;

/// Whether a client of this crate is open.
static OPEN: AtomicBool = AtomicBool::new(false);

/// The `MIDIUniqueID` of each source and destination of the Endpoints this process published, and
/// whether a listing has seen it: the process's own ports are never listed, to any client. An id
/// leaves once a listing that saw it finds the system no longer has it, so a client that opens
/// after another closed still hides an Endpoint that is still up.
static OWN: Mutex<Vec<(i32, bool)>> = Mutex::new(Vec::new());

/// Locked by a call of `publish` from before the Endpoint is made until its ids are in [`OWN`], so
/// no listing offers it as a port in between.
pub(super) static PUBLISHING: Mutex<()> = Mutex::new(());

/// The thread that makes the process's client and runs its loop.
static THREAD: ProcessThread = ProcessThread::new();

/// The state the process thread and the clients share.
static PROCESS: OnceLock<Process> = OnceLock::new();

/// The thread that made the process's client, and what it is asked for.
struct Process {
    /// The attempt to make the client that the thread is asked for.
    request: Mutex<Option<Request>>,
    /// Woken when there is a request.
    asked: Condvar,
    /// The process's client, once it is made.
    client: OnceLock<Client>,
    /// The open client, which a notification reaches.
    sink: Mutex<Option<Weak<Shared>>>,
    /// When a window of retries last ran out: the server was gone for all of it.
    last_timeout: Mutex<Option<Instant>>,
}

/// One attempt to make the client, and where its result goes.
struct Request {
    name: String,
    result: Arc<OneShot<Result<Client, tutti_core_midi::Error>>>,
}

/// The claim of the process's Core MIDI client by an open client of this crate. Dropping it lets
/// the next `open` have it.
#[derive(Debug)]
pub(super) struct Claim(());

/// Claims the client for the one whose state is `shared`.
///
/// # Errors
///
/// [`Error::ResourceBusy`] if a client of this crate is open already, and [`Error::Thread`] if the
/// operating system refuses the process's thread: the claim is then given up, and the next call
/// tries again.
pub(super) fn claim(shared: &Arc<Shared>) -> Result<Claim, Error> {
    if OPEN
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err(Error::ResourceBusy);
    }
    // Made before the thread, so an early return gives the claim up.
    let claim = Claim(());
    // The thread is the process's, so it is not the client's: no `Context::spawn`, which joins.
    THREAD.start(|| {
        std::thread::Builder::new()
            .name(crate::backend::THREAD_NAME.to_owned())
            .spawn(run)
    })?;
    *process().sink.lock() = Some(Arc::downgrade(shared));
    Ok(claim)
}

impl Drop for Claim {
    fn drop(&mut self) {
        *process().sink.lock() = None;
        OPEN.store(false, Ordering::Release);
    }
}

fn process() -> &'static Process {
    PROCESS.get_or_init(|| Process {
        request: Mutex::new(None),
        asked: Condvar::new(),
        client: OnceLock::new(),
        sink: Mutex::new(None),
        last_timeout: Mutex::new(None),
    })
}

/// Notes the ids of an Endpoint the process published.
pub(super) fn add_own(ids: &[i32]) {
    OWN.lock().extend(ids.iter().map(|id| (*id, false)));
}

/// The ids to leave out of a listing; `listed` are the ids of every source and destination the
/// system lists now. An id a listing saw and now finds missing is dropped.
pub(super) fn own_among(listed: &[i32]) -> Vec<i32> {
    let mut own = OWN.lock();
    for (id, seen) in own.iter_mut() {
        *seen |= listed.contains(id);
    }
    own.retain(|(id, seen)| !*seen || listed.contains(id));
    own.iter().map(|(id, _)| *id).collect()
}

/// The process's client, if it is made.
pub(super) fn client() -> Option<Client> {
    PROCESS
        .get()
        .and_then(|process| process.client.get().copied())
}

/// The instant of the last window of retries that ran out.
pub(super) fn last_timeout() -> Option<Instant> {
    *process().last_timeout.lock()
}

/// Notes that a window of retries ran out at `at`.
pub(super) fn record_timeout(at: Instant) {
    *process().last_timeout.lock() = Some(at);
}

/// Has the process thread make the client named `name`, once, and waits for it for at most `bound`.
///
/// # Errors
///
/// What `MIDIClientCreate` failed with, `ClientExists` where another user of the binding made the
/// client, and `None` if the thread did not answer within the bound.
pub(super) fn new_client(
    name: &str,
    bound: Duration,
) -> Option<Result<Client, tutti_core_midi::Error>> {
    let process = process();
    let result = Arc::new(OneShot::default());
    *process.request.lock() = Some(Request {
        name: name.to_owned(),
        result: Arc::clone(&result),
    });
    process.asked.notify_all();
    result.wait(bound)
}

/// The process thread's body: waits for a request to make the client, makes it, and then runs its
/// loop for the rest of the process.
fn run() {
    let process = process();
    loop {
        let mut request = process.request.lock();
        let Some(asked) = request.take() else {
            drop(process.asked.wait(request));
            continue;
        };
        let name = asked.name.clone();
        drop(request);
        match Client::new(&name, notify) {
            Ok(client) => {
                let _ = process.client.set(client);
                asked.result.set(Ok(client));
                break;
            }
            Err(error) => asked.result.set(Err(error)),
        }
    }
    // The loop the client's notifications arrive in: this thread made the client, so it is current here.
    let run_loop = RunLoop::current();
    loop {
        run_loop.run();
        // `run` returns at once when the loop has no source: wait rather than spin.
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A notification of the client: one that changes the ports has the open client list them again.
///
/// That is a source, a destination or a UMP Endpoint added, removed or changed, as the payload says
/// (`Notification::is_endpoint_change`): the four notifications of the UMP Endpoint manager (macOS
/// 15 and later) arrive here with the client's own, and the listing they cause reads the Endpoint's
/// `EndpointInfo` again, so a changed Endpoint or Function Block is reported as a changed port.
fn notify(notification: Notification) {
    if !notification.is_endpoint_change() {
        return;
    }
    let shared = process().sink.lock().as_ref().and_then(Weak::upgrade);
    if let Some(shared) = shared {
        shared.mark_changed();
    }
}
