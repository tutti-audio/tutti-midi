//! The [`TestSystem`] of tutti-midi-os, wrapped for what only these tests need: slow and flapping
//! ports, and sends that fail in ways a test picks.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::mpsc::{self, Receiver, Sender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tutti_midi_connection::Ports;

use crate::HANG_GUARD;
use tutti_midi_connection::tutti_midi_os::custom::{
    ClientInterface, Context, InputHandle, InputSink, Listing, OpenInput, OpenOutput, OutputHandle,
    OutputInterface, OutputSink,
};
use tutti_midi_connection::tutti_midi_os::testing::{TestBackend, TestSystem};
use tutti_midi_connection::tutti_midi_os::tutti_ump;
use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
use tutti_midi_connection::tutti_midi_os::tutti_ump::discovery::Protocols;
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_connection::tutti_midi_os::{
    Arrival, Builder, Error, OsPortIdentity, Port, PortDirection, PortId,
};

/// A [`TestSystem`] that can also be slow, and fail in odd ways.
#[derive(Clone)]
pub(crate) struct FaultySystem {
    system: TestSystem,
    faults: Arc<Mutex<Faults>>,
}

#[derive(Default)]
struct Faults {
    context: Option<Context>,
    /// The sinks of every input that was opened, to push to without telling.
    input_sinks: Vec<(PortId, InputSink)>,
    not_opened_count: usize,
    opened_count: usize,
    opened_output_count: usize,
    open_delay: Duration,
    /// Each open waits for one message of this, or for its sender to go.
    open_gate: Option<Arc<Mutex<Receiver<()>>>>,
    close_delay: Duration,
    /// Whether each input ends as soon as it is open.
    is_flapping: bool,
    /// What a port sends while it is being opened.
    first_packet: Option<Ump>,
    busy_outputs: BTreeSet<PortId>,
    output_close_delay: Duration,
    send_delay: Duration,
    send_failure: Option<SendFailure>,
    refusing_note_offs: BTreeSet<PortId>,
    /// How many more sends with a Note Off any port refuses.
    note_off_refusals: usize,
    /// For each send that was taken, its port and how long before its time it was.
    times_ahead: Vec<(PortId, Duration)>,
}

/// How the next send ends an output.
#[derive(Clone, Copy)]
pub(crate) enum SendFailure {
    /// The system says so as well, on the sender's thread.
    Reported,
    /// Only the send says that the output has ended.
    Unreported,
}

impl Default for FaultySystem {
    fn default() -> Self {
        Self {
            system: TestSystem::new().without_first_list(),
            faults: Arc::default(),
        }
    }
}

impl FaultySystem {
    fn lock(&self) -> MutexGuard<'_, Faults> {
        self.faults.lock().unwrap()
    }

    /// Opens the system with nothing listed yet.
    pub(crate) fn open(&self) -> Ports {
        self.open_with(Builder::new())
    }

    pub(crate) fn open_with(&self, builder: Builder) -> Ports {
        let system = self.clone();
        let builder = builder.custom(move |context| {
            system.lock().context = Some(context.clone());
            let backend = system.system.backend(context);
            Ok(FaultyBackend {
                backend,
                system: system.clone(),
            })
        });
        Ports::open_with(builder).unwrap()
    }

    /// Lists these ports, and no others.
    pub(crate) fn list(&self, ports: &[Port]) {
        self.list_replaced(ports, []);
    }

    /// Lists these ports, of which `replaced` are now other devices.
    pub(crate) fn list_replaced<const N: usize>(&self, ports: &[Port], replaced: [PortId; N]) {
        let listing = Listing::new(ports.to_vec()).with_replaced(replaced);
        self.system.list(listing);
    }

    /// Fails as a whole.
    pub(crate) fn fail(&self, error: Error) {
        self.system.fail(error);
    }

    /// Sends `packet` from the port to each input that is open on it.
    pub(crate) fn play(&self, port: &Port, packet: Ump) {
        self.system.receive(port, &[packet]);
    }

    fn input_sinks(&self, port: &Port) -> Vec<InputSink> {
        let faults = self.lock();
        let sinks = faults.input_sinks.iter();
        let of_port = sinks.filter(|(number, _)| *number == port.id);
        let sinks: Vec<_> = of_port.map(|(_, sink)| sink.clone()).collect();
        drop(faults);
        sinks.into_iter().filter(|sink| !sink.is_closed()).collect()
    }

    /// Queues `packet` this many times, and tells nobody. Call [`notify`](Self::notify) for that.
    pub(crate) fn push(&self, port: &Port, packet: Ump, count: usize) {
        for sink in self.input_sinks(port) {
            for _ in 0..count {
                sink.push(Arrival::new(packet, sink.now()));
            }
        }
    }

    pub(crate) fn notify(&self, port: &Port) {
        for sink in self.input_sinks(port) {
            sink.notify();
        }
    }

    /// Lets the inputs on the port fail, while it stays listed.
    pub(crate) fn break_port(&self, port: &Port, error: &Error) {
        self.system.fail_input(port, error.clone());
    }

    /// Lets the outputs on the port fail, while it stays listed.
    pub(crate) fn break_output(&self, port: &Port, error: &Error) {
        self.system.fail_output(port, error.clone());
    }

    /// Returns how many inputs are open on the port.
    pub(crate) fn count_open(&self, port: &Port) -> usize {
        self.system.open_input_count(port)
    }

    /// Returns how many outputs the system has not let go of on the port.
    pub(crate) fn count_open_outputs(&self, port: &Port) -> usize {
        self.system.open_output_count(port)
    }

    /// Returns how often a port could not be opened because another program has it.
    pub(crate) fn count_not_opened(&self) -> usize {
        self.lock().not_opened_count
    }

    /// Returns how often a port was opened.
    pub(crate) fn count_opened(&self) -> usize {
        self.lock().opened_count
    }

    /// Returns how many outputs were ever opened.
    pub(crate) fn count_opened_outputs(&self) -> usize {
        self.lock().opened_output_count
    }

    /// Lets each port send `packet` while it is being opened.
    pub(crate) fn set_first_packet(&self, packet: Ump) {
        self.lock().first_packet = Some(packet);
    }

    /// Sets how long the system takes to open a port.
    pub(crate) fn set_open_delay(&self, delay: Duration) {
        self.lock().open_delay = delay;
    }

    /// Lets no open finish until the returned sender says so, once for each, or is dropped.
    pub(crate) fn close_open_gate(&self) -> Sender<()> {
        let (sender, receiver) = mpsc::channel();
        self.lock().open_gate = Some(Arc::new(Mutex::new(receiver)));
        sender
    }

    /// Sets how long the system takes to close.
    pub(crate) fn set_close_delay(&self, delay: Duration) {
        self.lock().close_delay = delay;
    }

    /// Lets each input end as soon as it is open, while its port stays listed.
    pub(crate) fn set_flapping(&self) {
        self.lock().is_flapping = true;
    }

    /// Returns the time that each packet that the port was sent is for.
    pub(crate) fn sent_times(&self, port: &Port) -> Vec<(tutti_ump::Instant, Ump)> {
        self.system.sent(port).try_iter().collect()
    }

    /// Returns what has reached the port by now.
    pub(crate) fn delivered(&self, port: &Port) -> Vec<Ump> {
        let now = self.lock().context.as_ref().map(Context::now);
        let sent = self.system.sent(port);
        let delivered = sent
            .try_iter()
            .filter(|&(due, _)| now.is_none_or(|now| due <= now));
        delivered.map(|(_, packet)| packet).collect()
    }

    /// Returns what the port was given, with the time of each, also what is not due yet.
    pub(crate) fn scheduled(&self, port: &Port) -> Vec<(tutti_ump::Instant, Ump)> {
        self.system.sent(port).try_iter().collect()
    }

    /// Returns how long before its time each packet for the port was sent.
    pub(crate) fn times_ahead(&self, port: &Port) -> Vec<Duration> {
        let faults = self.lock();
        let sent = faults.times_ahead.iter();
        let of_port = sent.filter(|(number, _)| *number == port.id);
        of_port.map(|(_, ahead)| *ahead).collect()
    }

    /// Lets the next send to any port end its output.
    pub(crate) fn fail_next_send(&self, failure: SendFailure) {
        self.lock().send_failure = Some(failure);
    }

    /// Sets whether the port has no room for what is sent.
    pub(crate) fn set_full(&self, port: &Port, is_full: bool) {
        self.system.set_full(port, is_full);
    }

    /// Sets whether the port has no room for a send with a Note Off, while it takes all else.
    pub(crate) fn set_refusing_note_offs(&self, port: &Port, is_refusing: bool) {
        let mut faults = self.lock();
        if is_refusing {
            faults.refusing_note_offs.insert(port.id);
        } else {
            faults.refusing_note_offs.remove(&port.id);
        }
    }

    /// Lets the next `count` sends with a Note Off be refused.
    pub(crate) fn refuse_note_offs(&self, count: usize) {
        self.lock().note_off_refusals = count;
    }

    /// Sets how long the system takes to close an output.
    pub(crate) fn set_output_close_delay(&self, delay: Duration) {
        self.lock().output_close_delay = delay;
    }

    /// Sets how long the system takes for each call that sends.
    pub(crate) fn set_send_delay(&self, delay: Duration) {
        self.lock().send_delay = delay;
    }

    /// Sets whether another program has the port to itself for output, while input works.
    pub(crate) fn set_busy_for_output(&self, port: &Port, is_busy: bool) {
        let mut faults = self.lock();
        if is_busy {
            faults.busy_outputs.insert(port.id);
        } else {
            faults.busy_outputs.remove(&port.id);
        }
    }

    /// Refuses to open the port with `error`.
    pub(crate) fn refuse_to_open(&self, port: &Port, error: Error) {
        self.system.refuse_to_open(port, error);
    }

    /// Returns how often the port was opened.
    pub(crate) fn open_count(&self, port: &Port) -> usize {
        self.system.open_count(port)
    }

    /// Sets whether another program has the port to itself.
    pub(crate) fn set_busy(&self, port: &Port, is_busy: bool) {
        self.system
            .refuse_to_open(port, is_busy.then_some(Error::ResourceBusy));
    }
}

impl fmt::Debug for FaultySystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FaultySystem")
    }
}

#[derive(Debug)]
struct FaultyBackend {
    backend: TestBackend,
    system: FaultySystem,
}

impl FaultyBackend {
    /// Waits as long as an open takes, and counts one that another program stands in the way of.
    fn open<T>(&self, open: impl FnOnce(&TestBackend) -> Result<T, Error>) -> Result<T, Error> {
        let open_delay = self.system.lock().open_delay;
        std::thread::sleep(open_delay);
        let open_gate = self.system.lock().open_gate.clone();
        if let Some(open_gate) = open_gate {
            // A time out is a test that has failed already.
            let _ = open_gate.lock().unwrap().recv_timeout(HANG_GUARD);
        }
        let opened = open(&self.backend);
        let mut faults = self.system.lock();
        match &opened {
            Ok(_) => faults.opened_count += 1,
            Err(_) => faults.not_opened_count += 1,
        }
        opened
    }
}

impl ClientInterface for FaultyBackend {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        let port = request.port.id;
        let sink = request.sink.clone();
        let handle = self.open(|backend| backend.open_input(request))?;
        let mut faults = self.system.lock();
        faults.input_sinks.push((port, sink.clone()));
        if let Some(packet) = faults.first_packet {
            sink.push(Arrival::new(packet, sink.now()));
        }
        let is_flapping = faults.is_flapping;
        drop(faults);
        if is_flapping {
            sink.fail(Error::NotFound(port));
        }
        Ok(handle)
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        let port = request.port.id;
        let sink = request.sink.clone();
        if self.system.lock().busy_outputs.contains(&port) {
            self.system.lock().not_opened_count += 1;
            return Err(Error::ResourceBusy);
        }
        let inner = self.open(|backend| backend.open_output(request))?;
        self.system.lock().opened_output_count += 1;
        Ok(FaultyOutput {
            inner,
            system: self.system.clone(),
            port,
            sink,
        }
        .into())
    }

    fn close(&self) -> Result<(), Error> {
        let close_delay = self.system.lock().close_delay;
        std::thread::sleep(close_delay);
        // A context and a sink keep the client alive.
        let mut faults = self.system.lock();
        let context = faults.context.take();
        let input_sinks = std::mem::take(&mut faults.input_sinks);
        drop(faults);
        drop((context, input_sinks));
        self.backend.close()
    }
}

#[derive(Debug)]
struct FaultyOutput {
    inner: OutputHandle,
    system: FaultySystem,
    port: PortId,
    sink: OutputSink,
}

impl OutputInterface for FaultyOutput {
    fn send(&self, _: &[Ump]) -> Result<(), Error> {
        Err(Error::Unsupported("the connection sends at a time"))
    }

    fn send_at(&self, at: tutti_ump::Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        let delay = self.system.lock().send_delay;
        std::thread::sleep(delay);
        let mut faults = self.system.lock();
        if let Some(failure) = faults.send_failure.take() {
            drop(faults);
            if matches!(failure, SendFailure::Reported) {
                self.sink.fail(Error::ResourceBusy);
            }
            return Err(TrySendError::Disconnected(()));
        }
        let ends_a_note = |packet: &Ump| {
            let message = packet.decode();
            message.is_ok_and(|message| message.ended_note().is_some())
        };
        if packets.iter().any(ends_a_note) {
            if faults.refusing_note_offs.contains(&self.port) {
                return Err(TrySendError::Full(()));
            }
            if faults.note_off_refusals > 0 {
                faults.note_off_refusals -= 1;
                return Err(TrySendError::Full(()));
            }
        }
        drop(faults);
        let ahead = at.saturating_duration_since(self.sink.now());
        self.inner.as_interface().send_at(at, packets)?;
        let sent = packets.iter().map(|_| (self.port, ahead));
        self.system.lock().times_ahead.extend(sent);
        Ok(())
    }

    fn close(&self) -> Result<(), Error> {
        let delay = self.system.lock().output_close_delay;
        std::thread::sleep(delay);
        self.inner.as_interface().close()
    }

    fn release(&self) {
        self.inner.as_interface().release();
    }
}

/// Returns a port that sends to the computer. Ports with the same `name` have the same identity.
pub(crate) fn keyboard(id: u64, name: &str) -> Port {
    port(id, name, PortDirection::Input)
}

pub(crate) fn port(id: u64, name: &str, direction: PortDirection) -> Port {
    let identity = OsPortIdentity::Other(name.to_owned());
    Port::new(PortId::from(id), identity, name, direction)
        .with_protocols(Protocols::Midi1)
        .with_protocol(Protocol::Midi1)
}
