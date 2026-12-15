//! The ALSA client of the process: what it shares with its thread, and how the thread starts.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use thread_priority::{ThreadPriority, set_current_thread_priority};
use tutti_alsa::ClientId;
use tutti_rt_lock::Mutex;

use super::announce::AnnounceClient;
use super::input::{ThreadInput, open_input};
use super::output::open_output;
use super::own::{OwnClient, OwnClients};
use super::virtual_endpoint::publish;
use crate::custom::{
    ClientInterface, Context, InputHandle, OpenInput, OpenOutput, OutputHandle, Publish,
    SpawnedThread, VirtualEndpointHandle,
};
use crate::{Capabilities, Error};

/// The name of the thread this crate starts.
const THREAD_NAME: &str = "tutti-midi-os";

/// The ALSA backend: the process's sequencer clients and the thread that reads them.
#[derive(Debug)]
pub(crate) struct Alsa {
    shared: Shared,
    context: Context,
    thread: SpawnedThread,
}

impl ClientInterface for Alsa {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        let (port, sink) = request.into_parts();
        open_input(&self.shared, &self.context, port, sink).map(InputHandle::new)
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        let (port, sink) = request.into_parts();
        open_output(&self.shared, &self.context, port, sink).map(OutputHandle::new)
    }

    fn publish(&self, request: Publish<'_>) -> Result<VirtualEndpointHandle, Error> {
        publish(&self.shared, &self.context, request)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::new()
            .with_virtual_endpoint(true)
            .with_midi2(true)
            .with_endpoint_info(true)
            .with_sysex(true)
    }

    /// Wakes the thread, which sees the close, and waits for it to end.
    fn close(&self) -> Result<(), Error> {
        self.shared.wake();
        self.thread.join()
    }
}

impl Drop for Alsa {
    /// Wakes the thread before the field that joins it drops, so a client that was not closed
    /// first still ends.
    fn drop(&mut self) {
        self.shared.wake();
    }
}

/// What the client's handles and its thread share.
#[derive(Clone, Debug)]
pub(crate) struct Shared(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    /// The write end of the socket the thread polls: written to wake it.
    wake: UnixStream,
    clients: OwnClients,
    /// The inputs the thread has not taken yet.
    pending: Mutex<Vec<ThreadInput>>,
}

/// What the thread owns.
#[derive(Debug)]
pub(crate) struct ThreadState {
    pub(super) announce: AnnounceClient,
    /// The read end of the wake socket.
    pub(super) wake: UnixStream,
    /// The announce client is this crate's, for as long as the thread has it.
    #[allow(dead_code, reason = "kept until the thread ends, for its drop")]
    own: OwnClient,
}

impl ThreadState {
    /// The announce client and the read end of the wake socket, which the thread owns; the client's mark
    /// as this crate's goes with the thread's end.
    pub(super) fn into_thread(self) -> (AnnounceClient, UnixStream, OwnClient) {
        (self.announce, self.wake, self.own)
    }
}

impl Shared {
    /// Wakes the thread out of its wait. A socket that is full has the thread woken already.
    pub(crate) fn wake(&self) {
        let _ = (&self.0.wake).write(&[1]);
    }

    /// Notes that `id` is a client of this crate's, until the returned guard drops.
    pub(super) fn own(&self, id: ClientId) -> OwnClient {
        self.0.clients.add(id)
    }

    /// Whether `id` is a client of this crate's.
    pub(super) fn is_own(&self, id: ClientId) -> bool {
        self.0.clients.contains(id)
    }

    /// Hands an input to the thread, and wakes it to take it.
    pub(super) fn register(&self, input: ThreadInput) {
        self.0.pending.lock().push(input);
        self.wake();
    }

    /// The inputs handed to the thread since it last asked.
    pub(super) fn take_pending(&self) -> Vec<ThreadInput> {
        std::mem::take(&mut *self.0.pending.lock())
    }
}

/// Opens the announce client, subscribed to the announce port, and the wake socket.
///
/// # Errors
///
/// The call of alsa-lib or of the operating system that failed.
pub(super) fn parts(context: &Context) -> Result<(Shared, ThreadState), Error> {
    let socket = |error: std::io::Error| Error::os("socketpair", error.raw_os_error(), error);
    let (wake_tx, wake_rx) = UnixStream::pair().map_err(socket)?;
    wake_tx.set_nonblocking(true).map_err(socket)?;
    wake_rx.set_nonblocking(true).map_err(socket)?;
    let announce = AnnounceClient::open(&context.settings().name)?;
    let shared = Shared(Arc::new(Inner {
        wake: wake_tx,
        clients: OwnClients::default(),
        pending: Mutex::new(Vec::new()),
    }));
    // The announce client is ours before another client lists.
    let own = shared.own(announce.client.id());
    Ok((
        shared,
        ThreadState {
            announce,
            wake: wake_rx,
            own,
        },
    ))
}

/// Opens the backend: the announce client, and the thread, which asks for the highest priority the
/// system will give (best effort), lists the ports and serves the inputs until the client is
/// closed.
///
/// # Errors
///
/// What [`parts`] fails with, and [`Error::Thread`] if the operating system refuses the thread.
pub(crate) fn open(context: Context) -> Result<Arc<dyn ClientInterface>, Error> {
    let (shared, state) = parts(&context)?;
    let thread = {
        let (thread_context, shared) = (context.clone(), shared.clone());
        let body = move |_stop| {
            // The thread is the input path: a refusal (no permission to raise) leaves it at
            // normal priority.
            let _ = set_current_thread_priority(ThreadPriority::Max);
            super::thread::run(&thread_context, &shared, state)
        };
        context.spawn(THREAD_NAME, body)
    }?;
    Ok(Arc::new(Alsa {
        shared,
        context,
        thread,
    }))
}
