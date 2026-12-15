//! The ALSA client of the process: what it shares with its thread, and how the thread starts.

use std::collections::BTreeSet;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::thread::JoinHandle;

use thread_priority::{ThreadPriority, set_current_thread_priority};
use tutti_alsa::ClientId;
use tutti_rt_lock::Mutex;

use super::input::Registered;
use super::watch::Watch;
use crate::Error;
use crate::builder::Settings;
use crate::client::Core;

/// The name of the thread this crate starts.
const THREAD_NAME: &str = "tutti-midi-os";

/// The sequencer clients this crate opened, which a listing skips so the application's own ports
/// are never offered back.
type Clients = Arc<Mutex<BTreeSet<ClientId>>>;

/// A client of this crate's, in the set of [`Clients`] until it is dropped.
#[derive(Debug)]
pub(super) struct Own {
    clients: Clients,
    id: ClientId,
}

impl Drop for Own {
    fn drop(&mut self) {
        self.clients.lock().remove(&self.id);
    }
}

/// What the client's handles and its thread share.
#[derive(Debug)]
pub(crate) struct Platform {
    /// The write end of the socket the thread polls: written to wake it.
    wake: UnixStream,
    clients: Clients,
    /// The inputs the thread has not taken yet.
    pending: Mutex<Vec<Registered>>,
}

/// What the thread owns.
#[derive(Debug)]
pub(crate) struct Parts {
    pub(super) watch: Watch,
    /// The read end of the wake socket.
    pub(super) wake: UnixStream,
    /// The watch client is this crate's, for as long as the thread has it.
    _own: Own,
}

impl Parts {
    /// The watch and the read end of the wake socket, which the thread owns; the client's mark
    /// as this crate's goes with the thread's end.
    pub(super) fn into_thread(self) -> (Watch, UnixStream, Own) {
        (self.watch, self.wake, self._own)
    }
}

impl Platform {
    /// Wakes the thread out of its wait. A socket that is full has the thread woken already.
    pub(crate) fn wake(&self) {
        let _ = (&self.wake).write(&[1]);
    }

    /// Notes that `id` is a client of this crate's, until the returned guard drops.
    pub(super) fn own(&self, id: ClientId) -> Own {
        self.clients.lock().insert(id);
        Own {
            clients: Arc::clone(&self.clients),
            id,
        }
    }

    /// Whether `id` is a client of this crate's.
    pub(super) fn is_own(&self, id: ClientId) -> bool {
        self.clients.lock().contains(&id)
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

/// The name of a client opened for an input or an output: the client's name and `suffix`, cut at
/// a character boundary to the 63 bytes a sequencer client name keeps.
pub(super) fn client_name(name: &str, suffix: &str) -> String {
    let mut base = name.to_owned();
    while base.len() + suffix.len() > 63 {
        base.pop();
    }
    base + suffix
}

/// Opens the watch client, subscribed to the announce port, and the wake socket.
///
/// # Errors
///
/// The call of alsa-lib or of the operating system that failed.
pub(crate) fn open(settings: &Settings) -> Result<(Platform, Parts), Error> {
    let socket = |error: std::io::Error| Error::os("socketpair", error.raw_os_error(), error);
    let (wake_tx, wake_rx) = UnixStream::pair().map_err(socket)?;
    wake_tx.set_nonblocking(true).map_err(socket)?;
    wake_rx.set_nonblocking(true).map_err(socket)?;
    let watch = Watch::open(&settings.name)?;
    let platform = Platform {
        wake: wake_tx,
        clients: Arc::new(Mutex::new(BTreeSet::new())),
        pending: Mutex::new(Vec::new()),
    };
    // The watch client is ours before another client lists.
    let own = platform.own(watch.client.id());
    Ok((
        platform,
        Parts {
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
pub(crate) fn spawn(core: Arc<Core>, parts: Parts) -> Result<Option<JoinHandle<()>>, Error> {
    std::thread::Builder::new()
        .name(THREAD_NAME.to_owned())
        .spawn(move || {
            // The thread is the input path: a refusal (no permission to raise) leaves it at
            // normal priority.
            let _ = set_current_thread_priority(ThreadPriority::Max);
            core.run_thread(|| super::poll::run(&core, parts));
        })
        .map(Some)
        .map_err(|error| Error::Thread(Arc::new(error)))
}
