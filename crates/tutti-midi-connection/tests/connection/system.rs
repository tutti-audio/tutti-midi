//! A MIDI system whose ports the test plugs in, unplugs and plays.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::mpsc::TrySendError;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tutti_midi_connection::Ports;
use tutti_midi_connection::tutti_midi_os::custom::{
    ClientInterface, Context, InputHandle, InputInterface, InputSink, Listing, OpenInput,
    OpenOutput, OutputHandle, OutputInterface, OutputSink,
};
use tutti_midi_connection::tutti_midi_os::tutti_ump;
use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
use tutti_midi_connection::tutti_midi_os::tutti_ump::discovery::Protocols;
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_connection::tutti_midi_os::tutti_units::Losses;
use tutti_midi_connection::tutti_midi_os::{
    Arrival, Builder, Error, OsPortIdentity, Port, PortDirection, PortId,
};

#[derive(Clone, Default)]
pub(crate) struct TestSystem(Arc<Mutex<SystemState>>);

#[derive(Default)]
struct SystemState {
    context: Option<Context>,
    ports: Vec<Port>,
    open: BTreeMap<PortId, Vec<InputSink>>,
    busy: Vec<PortId>,
    not_opened_count: usize,
    opened_count: usize,
    open_delay: Duration,
    close_delay: Duration,
    /// Whether each input ends as soon as it is open.
    is_flapping: bool,
    /// What a port sends while it is being opened.
    first_packet: Option<Ump>,
    /// How long a close waits for scheduled packets, as the builder says.
    close_timeout: Duration,
    /// Every output that was opened.
    outputs: Vec<OpenedOutput>,
    /// What the outputs took, and have not discarded.
    scheduled: Vec<Scheduled>,
    busy_outputs: Vec<PortId>,
    full: Vec<PortId>,
    refusing_note_offs: Vec<PortId>,
    /// How many more sends with a Note Off any port refuses.
    note_off_refusals: usize,
    output_close_delay: Duration,
    send_delay: Duration,
    send_failure: Option<SendFailure>,
}

struct OpenedOutput {
    port: PortId,
    sink: OutputSink,
    is_open: bool,
}

/// A packet that an output took.
struct Scheduled {
    /// The index of the output in the system.
    output: usize,
    /// When it is due, in the client's clock.
    due: tutti_ump::Instant,
    /// How long after the call that is.
    ahead: Duration,
    packet: Ump,
}

/// How the next send ends an output.
#[derive(Clone, Copy)]
pub(crate) enum SendFailure {
    /// The system says so as well, on the sender's thread.
    Reported,
    /// Only the send says that the output has ended.
    Unreported,
}

impl TestSystem {
    fn lock(&self) -> MutexGuard<'_, SystemState> {
        self.0.lock().unwrap()
    }

    /// Opens the system with nothing listed yet.
    pub(crate) fn open(&self) -> Ports {
        self.open_with(Builder::new())
    }

    pub(crate) fn open_with(&self, builder: Builder) -> Ports {
        let system = self.clone();
        let builder = builder.custom(move |context| {
            let close_timeout = context.settings().close_timeout;
            system.lock().close_timeout = close_timeout;
            system.lock().context = Some(context);
            Ok(system.clone())
        });
        Ports::open_with(builder).unwrap()
    }

    /// Lists these ports, and no others.
    pub(crate) fn list(&self, ports: &[Port]) {
        self.list_replaced(ports, []);
    }

    /// Lists these ports, of which `replaced` are now other devices.
    pub(crate) fn list_replaced<const N: usize>(&self, ports: &[Port], replaced: [PortId; N]) {
        self.lock().ports = ports.to_vec();
        let listing = Listing::new(ports.to_vec()).with_replaced(replaced);
        self.context().list(listing);
    }

    /// Fails as a whole.
    pub(crate) fn fail(&self, error: Error) {
        self.context().fail(error);
    }

    fn context(&self) -> Context {
        self.lock().context.clone().unwrap()
    }

    /// Sends `packet` from the port to each input that is open on it.
    pub(crate) fn play(&self, port: &Port, packet: Ump) {
        for sink in self.sinks(port) {
            sink.push(Arrival::new(packet, sink.now()));
            sink.notify();
        }
    }

    /// Queues `packet` this many times, and tells nobody. Call [`notify`](Self::notify) for that.
    pub(crate) fn push(&self, port: &Port, packet: Ump, count: usize) {
        for sink in self.sinks(port) {
            for _ in 0..count {
                sink.push(Arrival::new(packet, sink.now()));
            }
        }
    }

    pub(crate) fn notify(&self, port: &Port) {
        for sink in self.sinks(port) {
            sink.notify();
        }
    }

    /// Lets the inputs on the port fail, while it stays listed.
    pub(crate) fn break_port(&self, port: &Port, error: &Error) {
        for sink in self.sinks(port) {
            sink.fail(error.clone());
        }
    }

    fn sinks(&self, port: &Port) -> Vec<InputSink> {
        let system = self.lock();
        let sinks = system.open.get(&port.id).cloned().unwrap_or_default();
        drop(system);
        sinks.into_iter().filter(|sink| !sink.is_closed()).collect()
    }

    /// Returns how many inputs are open on the port.
    pub(crate) fn count_open(&self, port: &Port) -> usize {
        self.sinks(port).len()
    }

    /// Returns how often a port could not be opened because another program has it.
    pub(crate) fn count_not_opened(&self) -> usize {
        self.lock().not_opened_count
    }

    /// Returns how often a port was opened.
    pub(crate) fn count_opened(&self) -> usize {
        self.lock().opened_count
    }

    /// Lets each port send `packet` while it is being opened.
    pub(crate) fn set_first_packet(&self, packet: Ump) {
        self.lock().first_packet = Some(packet);
    }

    /// Sets how long the system takes to open a port.
    pub(crate) fn set_open_delay(&self, delay: Duration) {
        self.lock().open_delay = delay;
    }

    /// Sets how long the system takes to close.
    pub(crate) fn set_close_delay(&self, delay: Duration) {
        self.lock().close_delay = delay;
    }

    /// Lets each input end as soon as it is open, while its port stays listed.
    pub(crate) fn set_flapping(&self) {
        self.lock().is_flapping = true;
    }

    /// Returns how many outputs the system has not let go of on the port. One that is still being
    /// closed counts.
    pub(crate) fn count_open_outputs(&self, port: &Port) -> usize {
        let system = self.lock();
        let outputs = system.outputs.iter();
        outputs
            .filter(|output| output.port == port.id && output.is_open)
            .count()
    }

    /// Returns how many outputs were ever opened.
    pub(crate) fn count_opened_outputs(&self) -> usize {
        self.lock().outputs.len()
    }

    /// Returns what has reached the port by now.
    pub(crate) fn delivered(&self, port: &Port) -> Vec<Ump> {
        let system = self.lock();
        let now = system.context.as_ref().map(Context::now);
        let scheduled = system.scheduled.iter();
        let delivered = scheduled.filter(|one| {
            system.outputs[one.output].port == port.id && now.is_none_or(|now| one.due <= now)
        });
        delivered.map(|one| one.packet).collect()
    }

    /// Returns how long before its time each packet for the port was sent.
    pub(crate) fn times_ahead(&self, port: &Port) -> Vec<Duration> {
        let system = self.lock();
        let scheduled = system.scheduled.iter();
        let of_port = scheduled.filter(|one| system.outputs[one.output].port == port.id);
        of_port.map(|one| one.ahead).collect()
    }

    fn output_sinks(&self, port: &Port) -> Vec<OutputSink> {
        let system = self.lock();
        let outputs = system.outputs.iter();
        let open = outputs.filter(|output| output.port == port.id && output.is_open);
        let sinks: Vec<_> = open.map(|output| output.sink.clone()).collect();
        drop(system);
        sinks.into_iter().filter(|sink| !sink.is_closed()).collect()
    }

    /// Lets the outputs on the port fail, while it stays listed.
    pub(crate) fn break_output(&self, port: &Port, error: &Error) {
        for sink in self.output_sinks(port) {
            sink.fail(error.clone());
        }
    }

    /// Lets the next send to any port end its output.
    pub(crate) fn fail_next_send(&self, failure: SendFailure) {
        self.lock().send_failure = Some(failure);
    }

    /// Sets whether the port has no room for what is sent.
    pub(crate) fn set_full(&self, port: &Port, is_full: bool) {
        let mut system = self.lock();
        system.full.retain(|full| *full != port.id);
        if is_full {
            system.full.push(port.id);
        }
    }

    /// Sets whether the port has no room for a send with a Note Off, while it takes all else.
    pub(crate) fn set_refusing_note_offs(&self, port: &Port, is_refusing: bool) {
        let mut system = self.lock();
        system
            .refusing_note_offs
            .retain(|refusing| *refusing != port.id);
        if is_refusing {
            system.refusing_note_offs.push(port.id);
        }
    }

    /// Lets the next `count` sends with a Note Off be refused.
    pub(crate) fn refuse_note_offs(&self, count: usize) {
        self.lock().note_off_refusals = count;
    }

    /// Returns what the port was given, with the time of each, also what is not due yet.
    pub(crate) fn scheduled(&self, port: &Port) -> Vec<(tutti_ump::Instant, Ump)> {
        let system = self.lock();
        let scheduled = system.scheduled.iter();
        let of_port = scheduled.filter(|one| system.outputs[one.output].port == port.id);
        of_port.map(|one| (one.due, one.packet)).collect()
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
        let mut system = self.lock();
        system.busy_outputs.retain(|busy| *busy != port.id);
        if is_busy {
            system.busy_outputs.push(port.id);
        }
    }

    /// Sets whether another program has the port to itself.
    pub(crate) fn set_busy(&self, port: &Port, is_busy: bool) {
        let mut system = self.lock();
        system.busy.retain(|busy| *busy != port.id);
        if is_busy {
            system.busy.push(port.id);
        }
    }
}

impl fmt::Debug for TestSystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TestSystem")
    }
}

impl ClientInterface for TestSystem {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        let open_delay = self.lock().open_delay;
        std::thread::sleep(open_delay);
        let mut system = self.lock();
        let id = request.port.id;
        if system.busy.contains(&id) {
            system.not_opened_count += 1;
            return Err(Error::ResourceBusy);
        }
        let sinks = system.open.entry(id).or_default();
        sinks.push(request.sink.clone());
        system.opened_count += 1;
        if let Some(packet) = system.first_packet {
            request.sink.push(Arrival::new(packet, request.sink.now()));
        }
        if system.is_flapping {
            drop(system);
            request.sink.fail(Error::NotFound(id));
        }
        Ok(TestInput.into())
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        let open_delay = self.lock().open_delay;
        std::thread::sleep(open_delay);
        let mut system = self.lock();
        let id = request.port.id;
        if system.busy.contains(&id) || system.busy_outputs.contains(&id) {
            system.not_opened_count += 1;
            return Err(Error::ResourceBusy);
        }
        let output = system.outputs.len();
        system.outputs.push(OpenedOutput {
            port: id,
            sink: request.sink,
            is_open: true,
        });
        Ok(TestOutput {
            system: self.clone(),
            output,
        }
        .into())
    }

    fn close(&self) -> Result<(), Error> {
        let close_delay = self.lock().close_delay;
        std::thread::sleep(close_delay);
        // The context keeps the client alive.
        let mut system = self.lock();
        let context = system.context.take();
        let open = std::mem::take(&mut system.open);
        drop(system);
        drop((context, open));
        Ok(())
    }
}

#[derive(Debug)]
struct TestInput;

impl InputInterface for TestInput {
    fn close(&self) -> Result<(), Error> {
        Ok(())
    }
}

struct TestOutput {
    system: TestSystem,
    /// Its index in the system.
    output: usize,
}

impl fmt::Debug for TestOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TestOutput")
    }
}

impl OutputInterface for TestOutput {
    fn send(&self, _: &[Ump]) -> Result<(), Error> {
        Err(Error::Unsupported("the connection sends at a time"))
    }

    fn send_at(&self, at: tutti_ump::Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        let delay = self.system.lock().send_delay;
        std::thread::sleep(delay);
        let mut system = self.system.lock();
        let opened = &system.outputs[self.output];
        let (port, sink) = (opened.port, opened.sink.clone());
        if let Some(failure) = system.send_failure.take() {
            drop(system);
            if matches!(failure, SendFailure::Reported) {
                sink.fail(Error::ResourceBusy);
            }
            return Err(TrySendError::Disconnected(()));
        }
        if system.full.contains(&port) {
            return Err(TrySendError::Full(()));
        }
        let ends_a_note = |packet: &Ump| {
            let message = packet.decode();
            message.is_ok_and(|message| message.ended_note().is_some())
        };
        if packets.iter().any(ends_a_note) {
            if system.refusing_note_offs.contains(&port) {
                return Err(TrySendError::Full(()));
            }
            if system.note_off_refusals > 0 {
                system.note_off_refusals -= 1;
                return Err(TrySendError::Full(()));
            }
        }
        let ahead = at.saturating_duration_since(sink.now());
        for &packet in packets {
            system.scheduled.push(Scheduled {
                output: self.output,
                due: at,
                ahead,
                packet,
            });
        }
        Ok(())
    }

    /// Waits for what is scheduled, for at most the close timeout.
    fn close(&self) -> Result<(), Error> {
        let system = self.system.lock();
        let (delay, timeout) = (system.output_close_delay, system.close_timeout);
        let sink = system.outputs[self.output].sink.clone();
        let scheduled = system.scheduled.iter();
        let own = scheduled.filter(|one| one.output == self.output);
        let last = own.map(|one| one.due).max();
        drop(system);
        std::thread::sleep(delay);
        let wait = last.map_or(Duration::ZERO, |last| {
            last.saturating_duration_since(sink.now())
        });
        std::thread::sleep(wait.min(timeout));
        let given_up = self.discard_later(sink.now());
        self.system.lock().outputs[self.output].is_open = false;
        if given_up == 0 {
            return Ok(());
        }
        let unsent = Losses::lost(given_up);
        sink.lose(unsent);
        Err(Error::timed_out("the scheduled packets").with_unsent(unsent))
    }

    fn release(&self) {
        let sink = self.system.lock().outputs[self.output].sink.clone();
        self.discard_later(sink.now());
        self.system.lock().outputs[self.output].is_open = false;
    }
}

impl TestOutput {
    /// Discards what is due after `now`, and returns how much that is.
    fn discard_later(&self, now: tutti_ump::Instant) -> u64 {
        let mut system = self.system.lock();
        let before = system.scheduled.len();
        system
            .scheduled
            .retain(|one| one.output != self.output || one.due <= now);
        (before - system.scheduled.len()) as u64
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
