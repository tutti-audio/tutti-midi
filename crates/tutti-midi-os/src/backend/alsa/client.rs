//! The ALSA client of the process: what it shares with its thread, and how the thread starts.

use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::thread::JoinHandle;

use thread_priority::{ThreadPriority, set_current_thread_priority};
use tutti_alsa::ClientId;
use tutti_rt_lock::Mutex;

use super::input::Registered;
use super::own::{OwnClient, OwnClients};
use super::poll::{Readiness, drain_wake, wait};
use super::watch::Watch;
use crate::Error;
use crate::builder::Settings;
use crate::shared::Core;

/// The name of the thread this crate starts.
const THREAD_NAME: &str = "tutti-midi-os";

/// What the client's handles and its thread share.
#[derive(Debug)]
pub(crate) struct Platform {
    /// The write end of the socket the thread polls: written to wake it.
    wake: UnixStream,
    clients: OwnClients,
    /// The inputs the thread has not taken yet.
    pending: Mutex<Vec<Registered>>,
}

/// What the thread owns.
#[derive(Debug)]
pub(crate) struct ThreadState {
    pub(super) watch: Watch,
    /// The read end of the wake socket.
    pub(super) wake: UnixStream,
    /// The watch client is this crate's, for as long as the thread has it.
    _own: OwnClient,
}

impl ThreadState {
    /// The watch and the read end of the wake socket, which the thread owns; the client's mark
    /// as this crate's goes with the thread's end.
    pub(super) fn into_thread(self) -> (Watch, UnixStream, OwnClient) {
        (self.watch, self.wake, self._own)
    }
}

impl Platform {
    /// Wakes the thread out of its wait. A socket that is full has the thread woken already.
    pub(crate) fn wake(&self) {
        let _ = (&self.wake).write(&[1]);
    }

    /// Notes that `id` is a client of this crate's, until the returned guard drops.
    pub(super) fn own(&self, id: ClientId) -> OwnClient {
        self.clients.add(id)
    }

    /// Whether `id` is a client of this crate's.
    pub(super) fn is_own(&self, id: ClientId) -> bool {
        self.clients.contains(id)
    }

    /// Hands an input to the thread, and wakes it to take it.
    pub(super) fn register(&self, input: Registered) {
        self.pending.lock().push(input);
        self.wake();
    }

    /// The inputs handed to the thread since it last asked.
    pub(super) fn take_pending(&self) -> Vec<Registered> {
        std::mem::take(&mut *self.pending.lock())
    }
}

/// Opens the watch client, subscribed to the announce port, and the wake socket.
///
/// # Errors
///
/// The call of alsa-lib or of the operating system that failed.
pub(crate) fn open(settings: &Settings) -> Result<(Platform, ThreadState), Error> {
    let socket = |error: std::io::Error| Error::os("socketpair", error.raw_os_error(), error);
    let (wake_tx, wake_rx) = UnixStream::pair().map_err(socket)?;
    wake_tx.set_nonblocking(true).map_err(socket)?;
    wake_rx.set_nonblocking(true).map_err(socket)?;
    let watch = Watch::open(&settings.name)?;
    let platform = Platform {
        wake: wake_tx,
        clients: OwnClients::default(),
        pending: Mutex::new(Vec::new()),
    };
    // The watch client is ours before another client lists.
    let own = platform.own(watch.client.id());
    Ok((
        platform,
        ThreadState {
            watch,
            wake: wake_rx,
            _own: own,
        },
    ))
}

/// Starts the thread: it asks for the highest priority the system will give (best effort), lists
/// the ports and serves the inputs until the client is closed.
///
/// # Errors
///
/// [`Error::Thread`] if the operating system refuses the thread.
pub(crate) fn spawn(core: Arc<Core>, parts: ThreadState) -> Result<Option<JoinHandle<()>>, Error> {
    std::thread::Builder::new()
        .name(THREAD_NAME.to_owned())
        .spawn(move || {
            // The thread is the input path: a refusal (no permission to raise) leaves it at
            // normal priority.
            let _ = set_current_thread_priority(ThreadPriority::Max);
            core.run_thread(|| run(&core, parts));
        })
        .map(Some)
        .map_err(|error| Error::Thread(Arc::new(error)))
}

/// The thread's body: lists the ports, then waits on the wake socket, the watch and every input,
/// and reads what is ready, until the client is closed.
///
/// Every wake is bounded: the watch's read takes at most 4096 events, and each input's at most
/// [`MAX_READ_EVENTS`](super::input::MAX_READ_EVENTS).
///
/// # Errors
///
/// What ends the client: a failed wait or a failed descriptor of the watch.
fn run(core: &Core, parts: ThreadState) -> Result<(), Error> {
    let (mut watch, wake, _own) = parts.into_thread();
    let mut inputs: Vec<Registered> = Vec::new();

    // The first listing: the announcements read until a quiet look are those of the ports it
    // lists. Until a look succeeds, the retry timer asks for another.
    let first = {
        let Watch {
            client, tracker, ..
        } = &mut watch;
        tracker.seed(
            || Watch::drain(client),
            || super::ports::look(client, |id| core.platform.is_own(id)),
        )
    };
    if let Some(report) = first
        && core.list(report.present, |handle| report.replaced.contains(&handle))
    {
        core.notify();
    }

    loop {
        if core.is_closed() {
            return Ok(());
        }
        inputs.extend(core.platform.take_pending());
        inputs.retain(|input| !input.state.status.is_closed());

        let timeout = watch.tracker.retry_after();
        let waited = {
            let groups: Vec<&[OwnedFd]> = std::iter::once(&watch.descriptors[..])
                .chain(inputs.iter().map(|input| &input.descriptors[..]))
                .collect();
            wait(&wake, &groups, timeout)
                .map_err(|error| Error::os("poll", error.raw_os_error(), error))?
        };
        if waited.woken {
            drain_wake(&wake);
        }
        // Stop is checked first.
        if core.is_closed() {
            return Ok(());
        }

        let mut delivered = false;
        let timed_out = !waited.woken
            && timeout.is_some()
            && waited.groups.iter().all(|group| *group == Readiness::Idle);
        match waited.groups[0] {
            Readiness::Broken => {
                return Err(Error::os(
                    "poll",
                    None,
                    io::Error::other("the descriptor of the sequencer's announce port failed"),
                ));
            }
            Readiness::Ready => delivered |= look(core, &mut watch, true),
            Readiness::Idle if timed_out => delivered |= look(core, &mut watch, false),
            Readiness::Idle => {}
        }
        for (input, readiness) in inputs.iter_mut().zip(&waited.groups[1..]) {
            if *readiness != Readiness::Idle {
                delivered |= input.read(core);
            }
        }
        if delivered {
            core.notify();
        }
    }
}

/// One look at the ports and what it reports, after a wake that read the announce port
/// (`announced`) or a retry timer. Returns whether an event was queued.
fn look(core: &Core, watch: &mut Watch, announced: bool) -> bool {
    let Watch {
        client, tracker, ..
    } = watch;
    let first = if announced {
        Watch::drain(client)
    } else {
        Default::default()
    };
    let report = tracker.step(
        first,
        || Watch::drain(client),
        || super::ports::look(client, |id| core.platform.is_own(id)),
    );
    report
        .is_some_and(|report| core.list(report.present, |handle| report.replaced.contains(&handle)))
}
