//! The backend under test: a loopback. What is sent to a port is delivered to every input open on
//! the same port, and the test steers the rest through [`Loopback`].

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tutti_midi_os::custom::{
    ClientInterface, Context, InputHandle, InputInterface, InputSink, Listing, OpenInput,
    OpenOutput, OutputHandle, OutputInterface, OutputSink, Publish, SpawnedThread, Stop,
    VirtualEndpointHandle, VirtualEndpointInterface,
};
use tutti_midi_os::tutti_ump::discovery::Protocols;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_ump::tutti_units::Losses;
use tutti_midi_os::tutti_ump::{Instant, Ump};
use tutti_midi_os::{
    Arrival, Builder, Capabilities, Client, Error, Event, OsPortIdentity, Port, PortDirection,
    PortId,
};

/// A bound that only guards a hang.
pub(crate) const HANG_GUARD: Duration = Duration::from_secs(30);

/// A note on, channel 1, key 60: Message Type 0x2, which the MIDI 1.0 Protocol uses and the MIDI
/// 2.0 Protocol does not (M2-104 sections 3.2.1.1 and 3.3.1).
pub(crate) const NOTE: Ump = Ump::masked([0x2090_3C64, 0, 0, 0]);

/// A MIDI 2.0 note on: Message Type 0x4, which the MIDI 1.0 Protocol does not use (section 3.2).
pub(crate) const NOTE_2: Ump = Ump::masked([0x4090_3C00, 0xC000_0000, 0, 0]);

/// A Flex Data Set Tempo: Message Type 0xD, which both Protocols use (sections 3.2.1.2 and 3.3.1)
/// and a MIDI 1.0 byte stream has no bytes for (section 6.2).
pub(crate) const FLEX_DATA: Ump = Ump::masked([0xD010_0000, 0x02FA_F080, 0, 0]);

/// The lock of a test's own state, which a failed assertion elsewhere may have poisoned.
fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the test reads and sets, shared with the backend's objects.
#[derive(Default)]
pub(crate) struct Shared {
    /// The calls of `open_input` and `open_output` that reached the backend.
    pub(crate) opens: AtomicUsize,
    /// The calls of `ClientInterface::close`.
    pub(crate) closes: AtomicUsize,
    /// The calls of `release`, on any handle.
    pub(crate) releases: AtomicUsize,
    /// How many `release` calls had been made when `ClientInterface::close` was called.
    pub(crate) releases_at_close: AtomicUsize,
    /// The calls of `close` on an input or an output.
    pub(crate) handle_closes: AtomicUsize,
    /// Whether the backend's thread has ended.
    pub(crate) thread_ended: AtomicBool,
    /// The error `ClientInterface::close` returns.
    pub(crate) close_error: Mutex<Option<Error>>,
    /// The error the next `open_input` or `open_output` returns.
    pub(crate) open_error: Mutex<Option<Error>>,
    /// The error the next `send` returns, with the packets it took before.
    pub(crate) send_error: Mutex<Option<Error>>,
    /// What `send` took, in order, with the port.
    pub(crate) sent: Mutex<Vec<(PortId, Ump)>>,
    /// What `send_at` holds, which the loopback delivers when asked.
    pub(crate) scheduled: Mutex<Vec<(PortId, Instant, Ump)>>,
    /// The error the next `close` of an input returns.
    pub(crate) input_close_error: Mutex<Option<Error>>,
    /// Whether the backend reports a MIDI 1.0 byte stream wire (`Capabilities::is_byte_stream`).
    pub(crate) byte_stream: AtomicBool,
    /// Whether `send_at` answers `Disconnected`.
    pub(crate) send_at_disconnected: AtomicBool,
    /// Whether `ClientInterface::close` panics.
    pub(crate) close_panics: AtomicBool,
    /// Whether `close` of an input or an output panics.
    pub(crate) handle_close_panics: AtomicBool,
    /// Whether `release` panics.
    pub(crate) release_panics: AtomicBool,
    /// How many packets `send_at` holds at most.
    pub(crate) schedule_capacity: AtomicUsize,
    /// Run inside `open_input` and `open_output`, after the backend counted the call.
    pub(crate) while_opening: Mutex<Option<Box<dyn FnMut(&Context) + Send>>>,
    inputs: Mutex<Vec<(PortId, InputSink)>>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Shared(..)")
    }
}

/// The connection.
#[derive(Debug)]
pub(crate) struct Loopback {
    pub(crate) context: Context,
    pub(crate) shared: Arc<Shared>,
    /// Dropped to end the backend's thread.
    stop: Mutex<Option<Sender<()>>>,
    thread: Mutex<Option<SpawnedThread>>,
}

impl Loopback {
    /// A loopback over `context`, with a thread that runs until it is closed.
    pub(crate) fn new(context: Context, shared: Arc<Shared>) -> Result<Self, Error> {
        let (stop, stopped): (Sender<()>, Receiver<()>) = mpsc::channel();
        let flag = Arc::clone(&shared);
        let thread = context.spawn("loopback", move |_stop: Stop| {
            // Ends when the sender drops.
            let _ = stopped.recv();
            flag.thread_ended.store(true, Ordering::SeqCst);
            Ok(())
        })?;
        Ok(Self {
            context,
            shared,
            stop: Mutex::new(Some(stop)),
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Gives the client the whole list `ports`.
    pub(crate) fn list(&self, ports: Vec<Port>) {
        self.context.list(Listing::new(ports));
    }

    /// Delivers `ump` to every input open on `port`, as a system would, then calls the hook once.
    pub(crate) fn deliver(&self, port: PortId, ump: Ump) {
        let sinks: Vec<InputSink> = locked(&self.shared.inputs)
            .iter()
            .filter(|(handle, _)| *handle == port)
            .map(|(_, sink)| sink.clone())
            .collect();
        deliver_to(&sinks, ump);
        self.context.notify();
    }

    /// The sink of the first input open on `port`.
    pub(crate) fn sink_of(&self, port: PortId) -> InputSink {
        locked(&self.shared.inputs)
            .iter()
            .find(|(handle, _)| *handle == port)
            .map(|(_, sink)| sink.clone())
            .expect("an input is open on the port")
    }

    fn opening(&self) -> Result<(), Error> {
        self.shared.opens.fetch_add(1, Ordering::SeqCst);
        if let Some(run) = locked(&self.shared.while_opening).as_mut() {
            run(&self.context);
        }
        locked(&self.shared.open_error).take().map_or(Ok(()), Err)
    }
}

/// Pushes `ump` to each sink, stamped now.
fn deliver_to(sinks: &[InputSink], ump: Ump) {
    for sink in sinks {
        sink.push(Arrival::new(ump, sink.now()));
    }
}

impl ClientInterface for Loopback {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        self.opening()?;
        let OpenInput { port, sink, .. } = request;
        locked(&self.shared.inputs).push((port.id, sink));
        Ok(LoopInput {
            shared: Arc::clone(&self.shared),
        }
        .into())
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        self.opening()?;
        let OpenOutput { port, sink, .. } = request;
        Ok(LoopOutput::new(port.id, sink, Arc::clone(&self.shared)).into())
    }

    fn publish(&self, request: Publish<'_>) -> Result<VirtualEndpointHandle, Error> {
        let Publish { input, output, .. } = request;
        let port = PortId::from(1000);
        locked(&self.shared.inputs).push((port, input));
        Ok(VirtualEndpointHandle::new(
            port,
            LoopInput {
                shared: Arc::clone(&self.shared),
            },
            LoopOutput::new(port, output, Arc::clone(&self.shared)),
        ))
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::new()
            .with_virtual_endpoint(true)
            .with_sysex(true)
            .with_byte_stream(self.shared.byte_stream.load(Ordering::SeqCst))
    }

    fn close(&self) -> Result<(), Error> {
        self.shared.closes.fetch_add(1, Ordering::SeqCst);
        assert!(
            !self.shared.close_panics.load(Ordering::SeqCst),
            "close panics"
        );
        self.shared.releases_at_close.store(
            self.shared.releases.load(Ordering::SeqCst),
            Ordering::SeqCst,
        );
        drop(locked(&self.stop).take());
        // The thread was made by `Context::spawn`: joining it waits for the end the sender's drop
        // gave it.
        let thread = locked(&self.thread).take();
        let joined = thread.map_or(Ok(()), |thread| thread.join());
        locked(&self.shared.close_error)
            .take()
            .map_or(Ok(()), Err)
            .and(joined)
    }
}

/// A port opened for input.
#[derive(Debug)]
pub(crate) struct LoopInput {
    shared: Arc<Shared>,
}

impl InputInterface for LoopInput {
    fn close(&self) -> Result<(), Error> {
        self.shared.handle_closes.fetch_add(1, Ordering::SeqCst);
        assert!(
            !self.shared.handle_close_panics.load(Ordering::SeqCst),
            "close of an input panics"
        );
        locked(&self.shared.input_close_error)
            .take()
            .map_or(Ok(()), Err)
    }

    fn release(&self) {
        self.shared.releases.fetch_add(1, Ordering::SeqCst);
        assert!(
            !self.shared.release_panics.load(Ordering::SeqCst),
            "release panics"
        );
    }
}

/// The same object is a published Endpoint's: it ends as an input does.
impl VirtualEndpointInterface for LoopInput {
    fn close(&self) -> Result<(), Error> {
        InputInterface::close(self)
    }

    fn release(&self) {
        InputInterface::release(self);
    }
}

/// A port opened for output: `send` loops to the inputs on the port.
#[derive(Debug)]
pub(crate) struct LoopOutput {
    port: PortId,
    sink: OutputSink,
    shared: Arc<Shared>,
}

impl LoopOutput {
    fn new(port: PortId, sink: OutputSink, shared: Arc<Shared>) -> Self {
        Self { port, sink, shared }
    }

    /// The sink the output reports to.
    pub(crate) fn sink(&self) -> &OutputSink {
        &self.sink
    }

    fn loop_back(&self, ump: Ump) {
        let sinks: Vec<InputSink> = locked(&self.shared.inputs)
            .iter()
            .filter(|(handle, _)| *handle == self.port)
            .map(|(_, sink)| sink.clone())
            .collect();
        deliver_to(&sinks, ump);
    }
}

impl OutputInterface for LoopOutput {
    fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        if let Some(error) = locked(&self.shared.send_error).take() {
            return Err(error);
        }
        for packet in packets {
            locked(&self.shared.sent).push((self.port, *packet));
            self.loop_back(*packet);
        }
        Ok(())
    }

    fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        if self.shared.send_at_disconnected.load(Ordering::SeqCst) {
            return Err(TrySendError::Disconnected(()));
        }
        let mut scheduled = locked(&self.shared.scheduled);
        if scheduled.len() + packets.len() > self.shared.schedule_capacity.load(Ordering::SeqCst) {
            return Err(TrySendError::Full(()));
        }
        scheduled.extend(packets.iter().map(|packet| (self.port, at, *packet)));
        Ok(())
    }

    fn scheduled(&self) -> usize {
        locked(&self.shared.scheduled).len()
    }

    fn close(&self) -> Result<(), Error> {
        self.shared.handle_closes.fetch_add(1, Ordering::SeqCst);
        assert!(
            !self.shared.handle_close_panics.load(Ordering::SeqCst),
            "close of an output panics"
        );
        let scheduled = locked(&self.shared.scheduled).len();
        if scheduled > 0 {
            let unsent = Losses::lost(scheduled as u64);
            self.sink.lose(unsent);
            return Err(
                Error::timed_out("the scheduled packets to be delivered").with_unsent(unsent)
            );
        }
        Ok(())
    }

    fn release(&self) {
        self.shared.releases.fetch_add(1, Ordering::SeqCst);
    }
}

/// A backend with only what the traits require: every default of theirs.
#[derive(Debug)]
pub(crate) struct Minimal;

impl ClientInterface for Minimal {
    fn open_input(&self, _: OpenInput<'_>) -> Result<InputHandle, Error> {
        Ok(MinimalInput.into())
    }

    fn open_output(&self, _: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        Ok(MinimalOutput.into())
    }
}

#[derive(Debug)]
pub(crate) struct MinimalInput;

impl InputInterface for MinimalInput {
    fn close(&self) -> Result<(), Error> {
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) struct MinimalOutput;

impl OutputInterface for MinimalOutput {
    fn send(&self, _: &[Ump]) -> Result<(), Error> {
        Ok(())
    }

    fn close(&self) -> Result<(), Error> {
        Ok(())
    }
}

/// A port of the loopback, in MIDI 1.0.
pub(crate) fn port(number: u64, direction: PortDirection) -> Port {
    Port::new(
        PortId::from(number),
        OsPortIdentity::Other(format!("loop-{number}")),
        format!("Loop {number}"),
        direction,
    )
    .with_protocols(Protocols::Midi1)
    .with_protocol(Protocol::Midi1)
}

/// A port in `protocol` (and the protocols it supports: all, if the protocol is not agreed).
pub(crate) fn port_in(number: u64, direction: PortDirection, protocol: Option<Protocol>) -> Port {
    let mut port = port(number, direction);
    port.protocol = protocol;
    port.protocols = Some(match protocol {
        Some(Protocol::Midi1) => Protocols::Midi1,
        Some(Protocol::Midi2) => Protocols::Midi2,
        None => Protocols::Both,
    });
    port
}

/// What a test holds of a client it opened over a [`Loopback`].
pub(crate) struct Rig {
    pub(crate) client: Client,
    pub(crate) shared: Arc<Shared>,
    /// Counts the calls of the hook.
    pub(crate) hook_calls: Arc<AtomicUsize>,
}

impl Rig {
    /// A client over a loopback listing `ports` at once, with `configure` applied to its builder.
    pub(crate) fn with(ports: Vec<Port>, configure: impl FnOnce(Builder) -> Builder) -> Self {
        let shared = Arc::new(Shared::default());
        shared.schedule_capacity.store(4, Ordering::SeqCst);
        let hook_calls = Arc::new(AtomicUsize::new(0));
        let builder = Builder::new().notify({
            let calls = Arc::clone(&hook_calls);
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
            }
        });
        let client = configure(builder)
            .custom({
                let shared = Arc::clone(&shared);
                move |context| {
                    let loopback = Loopback::new(context, shared)?;
                    loopback.list(ports);
                    Ok(loopback)
                }
            })
            .open()
            .expect("a client");
        Self {
            client,
            shared,
            hook_calls,
        }
    }

    /// A client over a loopback with `ports`, with the builder's defaults.
    pub(crate) fn open(ports: Vec<Port>) -> Self {
        Self::with(ports, |builder| builder)
    }

    /// The backend, as the type it was made as.
    pub(crate) fn loopback(&self) -> &Loopback {
        self.client
            .as_custom()
            .expect("the client's backend is a loopback")
    }

    /// The calls of the hook so far.
    pub(crate) fn hook_calls(&self) -> usize {
        self.hook_calls.load(Ordering::SeqCst)
    }

    /// Reads every event queued.
    pub(crate) fn events(&self) -> Vec<Event> {
        std::iter::from_fn(|| self.client.next_event()).collect()
    }
}

/// A client over a loopback whose hook runs `action` on the client, which it reaches through the
/// returned `Arc`: the way to call the client from inside the hook.
pub(crate) fn reentrant(
    ports: Vec<Port>,
    action: impl Fn(&Client) + Send + Sync + 'static,
) -> (Arc<Client>, Arc<Shared>) {
    let slot: Arc<std::sync::OnceLock<Arc<Client>>> = Arc::new(std::sync::OnceLock::new());
    let shared = Arc::new(Shared::default());
    let client = Arc::new(
        Builder::new()
            .notify({
                let slot = Arc::clone(&slot);
                move || {
                    if let Some(client) = slot.get() {
                        action(client);
                    }
                }
            })
            .custom({
                let shared = Arc::clone(&shared);
                move |context| {
                    let loopback = Loopback::new(context, shared)?;
                    loopback.list(ports);
                    Ok(loopback)
                }
            })
            .open()
            .expect("a client"),
    );
    slot.set(Arc::clone(&client)).expect("set once");
    (client, shared)
}
