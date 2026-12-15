//! The ALSA client of the process: what it shares with its thread, and how the thread starts.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::thread::JoinHandle;

use thread_priority::{ThreadPriority, set_current_thread_priority};
use tutti_alsa::ClientId;
use tutti_rt_lock::Mutex;

use super::input::ThreadInput;
use super::own::{OwnClient, OwnClients};
use super::watch::Watch;
use crate::Error;
use crate::builder::Settings;
use crate::core::Core;

/// The name of the thread this crate starts.
const THREAD_NAME: &str = "tutti-midi-os";

/// What the client's handles and its thread share.
#[derive(Debug)]
pub(crate) struct Platform {
    /// The write end of the socket the thread polls: written to wake it.
    wake: UnixStream,
    clients: OwnClients,
    /// The inputs the thread has not taken yet.
    pending: Mutex<Vec<ThreadInput>>,
}

/// What the thread owns.
#[derive(Debug)]
pub(crate) struct ThreadState {
    pub(super) watch: Watch,
    /// The read end of the wake socket.
    pub(super) wake: UnixStream,
    /// The watch client is this crate's, for as long as the thread has it.
    #[allow(dead_code, reason = "held until the thread ends, for its drop")]
    own: OwnClient,
}

impl ThreadState {
    /// The watch and the read end of the wake socket, which the thread owns; the client's mark
    /// as this crate's goes with the thread's end.
    pub(super) fn into_thread(self) -> (Watch, UnixStream, OwnClient) {
        (self.watch, self.wake, self.own)
    }
}

impl Platform {
    /// The backend: ALSA's.
    pub(crate) fn backend(&self) -> crate::Backend {
        crate::Backend::Alsa
    }

    /// Wakes the thread out of its wait. A socket that is full has the thread woken already.
    pub(crate) fn wake(&self) {
        let _ = (&self.wake).write(&[1]);
    }

    /// Called when the client closes: wakes the thread, which sees it.
    pub(crate) fn close(&self) -> Result<(), Error> {
        self.wake();
        Ok(())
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
    pub(super) fn register(&self, input: ThreadInput) {
        self.pending.lock().push(input);
        self.wake();
    }

    /// The inputs handed to the thread since it last asked.
    pub(super) fn take_pending(&self) -> Vec<ThreadInput> {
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
            own,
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
            core.run_thread(|| super::thread::run(&core, parts));
        })
        .map(Some)
        .map_err(|error| Error::Thread(Arc::new(error)))
}
