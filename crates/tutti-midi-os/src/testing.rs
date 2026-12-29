//! A MIDI system for tests, whose ports the test plugs in, unplugs and plays. It needs the
//! `test-system` feature, for `[dev-dependencies]`.
//!
//! [`TestSystem`] is a [backend](crate::custom) like any other: give the [`Builder`] that
//! [`TestSystem::builder`] returns to the code under test, and keep a clone. No port of the
//! computer is touched.
//!
//! The module is not there in a web browser (`wasm32-unknown-unknown`), where
//! [`Builder::custom`] cannot be given what a backend keeps there.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::mpsc::{self, Receiver, Sender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tutti_ump::discovery::Protocols;
use tutti_ump::stream::Protocol;
use tutti_ump::{Instant, Ump};
use tutti_units::Losses;

use crate::custom::{
    ClientInterface, Context, InputHandle, InputInterface, InputSink, Listing, OpenInput,
    OpenOutput, OutputHandle, OutputInterface, OutputSink, Publish, VirtualEndpointHandle,
    VirtualEndpointInterface,
};
use crate::{Arrival, Builder, Error, OsPortIdentity, Port, PortDirection, PortId};

/// A MIDI system for tests, which lists, receives and fails when the test says so.
///
/// All clones are one system. Nothing happens by itself: ports come with
/// [`plug_in`](Self::plug_in), [`receive`](Self::receive) hands packets to the program on the
/// thread that calls, and [`sent`](Self::sent) gives what the program sent.
///
/// It takes what is sent at once, with the time it is for. A close of an output waits until the
/// last of those times, for at most [`Builder::close_timeout`], and counts what is due later as
/// lost, as a system does.
///
/// A virtual Endpoint that the program publishes is one more port, of both directions, which
/// [`published`](Self::published) gives: the test plays it with [`receive`](Self::receive) and
/// reads it with [`sent`](Self::sent), as any other. It serves one [`Client`](crate::Client) at a
/// time.
///
/// # Examples
///
/// Testing that a program plays what a keyboard sends:
///
/// ```
/// use tutti_midi_os::testing::TestSystem;
/// use tutti_midi_os::tutti_ump::Ump;
/// use tutti_midi_os::PortDirection;
///
/// # fn main() -> Result<(), tutti_midi_os::Error> {
/// let system = TestSystem::new();
/// let keyboard = system.plug_in("Keyboard", PortDirection::Input);
/// let synth = system.plug_in("Synth", PortDirection::Output);
/// let client = system.builder().open()?;
///
/// let input = client.open_input(&keyboard)?;
/// let output = client.open_output(&synth)?;
/// let sent = system.sent(&synth);
///
/// let note = Ump::masked([0x2090_3C64, 0, 0, 0]);
/// assert!(system.receive(&keyboard, &[note]));
/// while let Some(arrival) = input.next_event() {
///     output.send(&[arrival.ump])?;
/// }
/// assert_eq!(sent.try_recv().map(|(_, packet)| packet), Ok(note));
///
/// system.unplug(&keyboard);
/// assert!(input.is_closed());
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Default)]
pub struct TestSystem(Arc<Mutex<SystemState>>);

#[derive(Default)]
struct SystemState {
    /// The client that is open.
    context: Option<Context>,
    ports: Vec<Port>,
    /// The virtual Endpoints of the program, which are not in the list it is given.
    published: Vec<Port>,
    /// Every number that [`TestSystem::plug_in`] may not give again.
    used_port_numbers: BTreeSet<PortId>,
    /// Whether the client is given no list until the test changes the ports.
    is_first_list_delayed: bool,
    inputs: Vec<(PortId, InputSink)>,
    outputs: Vec<OpenedOutput>,
    /// Why the ports that cannot be opened cannot.
    open_refusals: BTreeMap<PortId, Error>,
    full_ports: BTreeSet<PortId>,
    open_counts: BTreeMap<PortId, usize>,
    /// What each port was sent.
    sent_packets: BTreeMap<PortId, Vec<(Instant, Ump)>>,
    /// Those who get what a port is sent from now on.
    sent_receivers: Vec<(PortId, Sender<(Instant, Ump)>)>,
}

struct OpenedOutput {
    port: PortId,
    sink: OutputSink,
    is_open: bool,
    /// The times of what it took.
    send_times: Vec<Instant>,
}

impl TestSystem {
    /// Creates a system with no ports.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Gives a client no list of ports when it opens: its first list comes with the next
    /// [`plug_in`](Self::plug_in), [`unplug`](Self::unplug) or [`list`](Self::list).
    ///
    /// Without this, a client has the ports of the system, also none, as soon as it opens.
    #[must_use]
    pub fn without_first_list(self) -> Self {
        self.lock().is_first_list_delayed = true;
        self
    }

    /// Returns a [`Builder`] whose [`Client`](crate::Client) is of this system.
    pub fn builder(&self) -> Builder {
        let system = self.clone();
        Builder::new().custom(move |context| Ok(system.backend(context)))
    }

    /// Returns the backend for `context`, for a backend that wraps this one (see
    /// [wrapping a backend](crate::custom#wrapping-a-backend)). [`builder`](Self::builder) calls
    /// it for you.
    #[must_use]
    pub fn backend(&self, context: Context) -> TestBackend {
        let mut state = self.lock();
        let listing = (!state.is_first_list_delayed).then(|| Listing::new(state.ports.clone()));
        state.context = Some(context.clone());
        drop(state);
        if let Some(listing) = listing {
            context.list(listing);
        }
        TestBackend(self.clone())
    }

    /// Plugs in a port of MIDI 1.0, and returns it.
    ///
    /// Its [identity](Port::identity) is made from `name`, so a port that is plugged in again is
    /// the same device. Its number is new each time. For another kind of port, give
    /// [`list`](Self::list) one of your own.
    ///
    /// # Panics
    ///
    /// Never: there are more numbers than ports.
    pub fn plug_in(&self, name: &str, direction: PortDirection) -> Port {
        let mut state = self.lock();
        let number = state.take_port_number();
        let identity = OsPortIdentity::Other(name.to_owned());
        let port = Port::new(number, identity, name, direction)
            .with_protocols(Protocols::Midi1)
            .with_protocol(Protocol::Midi1);
        state.ports.push(port.clone());
        drop(state);
        self.give_client_list(Vec::new());
        port
    }

    /// Unplugs the port. What is open on it ends with [`Error::NotFound`].
    pub fn unplug(&self, port: &Port) {
        self.lock().ports.retain(|listed| listed.id != port.id);
        self.give_client_list(Vec::new());
    }

    /// Makes `listing` the whole list of ports, such as to change the protocol of one.
    pub fn list(&self, listing: Listing) {
        let mut state = self.lock();
        state.ports = listing.ports().to_vec();
        let numbers = listing.ports().iter().map(|port| port.id);
        state.used_port_numbers.extend(numbers);
        drop(state);
        self.give_client_list(listing.replaced().collect());
    }

    /// Gives the client the ports of the system, of which `replaced` are now other devices.
    fn give_client_list(&self, replaced: Vec<PortId>) {
        let mut state = self.lock();
        state.is_first_list_delayed = false;
        let context = state.context.clone();
        drop(state);
        // Not under the lock of the system, as this calls the program. The ports are read inside, so
        // that of two changes at once the last list is the one that stays.
        if let Some(context) = context {
            context.list_with(|| Listing::new(self.lock().ports.clone()).with_replaced(replaced));
        }
    }

    /// Fails as a whole, such as a service that stops.
    pub fn fail(&self, error: Error) {
        let context = self.lock().context.clone();
        if let Some(context) = context {
            context.fail(error);
        }
    }

    /// Hands `packets` to each input that is open on the port, stamped now. Returns whether one is.
    pub fn receive(&self, port: &Port, packets: &[Ump]) -> bool {
        let sinks = self.input_sinks(port);
        for sink in &sinks {
            for &packet in packets {
                sink.push(Arrival::new(packet, sink.now()));
            }
            sink.notify();
        }
        !sinks.is_empty()
    }

    /// Returns the virtual Endpoints that the program has published and not removed, the oldest
    /// first. Each is named as it was published.
    ///
    /// # Examples
    ///
    /// Testing what a program says to those who read its port:
    ///
    /// ```no_run
    /// use tutti_midi_os::testing::TestSystem;
    ///
    /// # fn demo(system: &TestSystem) {
    /// let port = system.published().remove(0);
    /// let sent = system.sent(&port);
    /// # }
    /// ```
    #[must_use]
    pub fn published(&self) -> Vec<Port> {
        self.lock().published.clone()
    }

    /// Returns what the port is sent: all of it so far, and then what follows. Each packet comes
    /// with the time it is for, in the [client's clock](crate::Client::now).
    ///
    /// What has been sent by now is `sent(port).try_iter()`. To wait for a packet, call
    /// [`recv_timeout`](Receiver::recv_timeout).
    pub fn sent(&self, port: &Port) -> Receiver<(Instant, Ump)> {
        let (sender, receiver) = mpsc::channel();
        let mut state = self.lock();
        for &packet in state.sent_packets.get(&port.id).into_iter().flatten() {
            // The receiver is here.
            let _ = sender.send(packet);
        }
        state.sent_receivers.push((port.id, sender));
        receiver
    }

    /// Refuses to open the port with `error`, such as [`Error::ResourceBusy`] for one that another
    /// program has. `None` lets it be opened again.
    pub fn refuse_to_open(&self, port: &Port, error: impl Into<Option<Error>>) {
        let mut state = self.lock();
        match error.into() {
            Some(error) => state.open_refusals.insert(port.id, error),
            None => state.open_refusals.remove(&port.id),
        };
    }

    /// Sets whether the port has no room for what is sent.
    pub fn set_full(&self, port: &Port, is_full: bool) {
        let mut state = self.lock();
        if is_full {
            state.full_ports.insert(port.id);
        } else {
            state.full_ports.remove(&port.id);
        }
    }

    /// Lets the inputs that are open on the port fail, while it stays listed.
    pub fn fail_input(&self, port: &Port, error: Error) {
        for sink in self.input_sinks(port) {
            sink.fail(error.clone());
        }
    }

    /// Lets the outputs that are open on the port fail, while it stays listed.
    pub fn fail_output(&self, port: &Port, error: Error) {
        let state = self.lock();
        let outputs = state.outputs.iter();
        let open = outputs.filter(|output| output.port == port.id && output.is_open);
        let sinks: Vec<_> = open.map(|output| output.sink.clone()).collect();
        drop(state);
        for sink in sinks.into_iter().filter(|sink| !sink.is_closed()) {
            sink.fail(error.clone());
        }
    }

    /// Returns how often the port was opened, for input and output together.
    #[must_use]
    pub fn open_count(&self, port: &Port) -> usize {
        self.lock().open_counts.get(&port.id).copied().unwrap_or(0)
    }

    /// Returns how many inputs are open on the port now.
    #[must_use]
    pub fn open_input_count(&self, port: &Port) -> usize {
        self.input_sinks(port).len()
    }

    /// Returns how many outputs are open on the port now. One that is being closed still counts.
    #[must_use]
    pub fn open_output_count(&self, port: &Port) -> usize {
        let state = self.lock();
        let outputs = state.outputs.iter();
        outputs
            .filter(|output| output.port == port.id && output.is_open)
            .count()
    }

    fn input_sinks(&self, port: &Port) -> Vec<InputSink> {
        let state = self.lock();
        let inputs = state.inputs.iter();
        let of_port = inputs.filter(|(number, _)| *number == port.id);
        let sinks: Vec<_> = of_port.map(|(_, sink)| sink.clone()).collect();
        drop(state);
        sinks.into_iter().filter(|sink| !sink.is_closed()).collect()
    }

    fn lock(&self) -> MutexGuard<'_, SystemState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for TestSystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ports = self.lock().ports.clone();
        f.debug_struct("TestSystem")
            .field("ports", &ports)
            .finish_non_exhaustive()
    }
}

/// The backend of a [`TestSystem`], from [`TestSystem::backend`].
#[derive(Debug)]
pub struct TestBackend(TestSystem);

impl SystemState {
    /// Returns a number that no port has had.
    fn take_port_number(&mut self) -> PortId {
        let number = (1..)
            .map(PortId::from)
            .find(|number| !self.used_port_numbers.contains(number))
            .expect("there are more numbers than ports");
        self.used_port_numbers.insert(number);
        number
    }

    /// Takes on an output of `port`, and returns its index.
    fn add_output(&mut self, port: PortId, sink: OutputSink) -> usize {
        self.outputs.push(OpenedOutput {
            port,
            sink,
            is_open: true,
            send_times: Vec::new(),
        });
        self.outputs.len() - 1
    }

    /// Returns why the port cannot be opened, and counts it if it can.
    fn check_and_count_open(&mut self, port: PortId) -> Result<(), Error> {
        if let Some(error) = self.open_refusals.get(&port) {
            return Err(error.clone());
        }
        *self.open_counts.entry(port).or_default() += 1;
        Ok(())
    }
}

impl ClientInterface for TestBackend {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        let mut state = self.0.lock();
        state.check_and_count_open(request.port.id)?;
        state.inputs.retain(|(_, sink)| !sink.is_closed());
        state.inputs.push((request.port.id, request.sink));
        Ok(TestInput.into())
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        let mut state = self.0.lock();
        state.check_and_count_open(request.port.id)?;
        let index = state.add_output(request.port.id, request.sink);
        Ok(TestOutput {
            system: self.0.clone(),
            index,
        }
        .into())
    }

    fn publish(&self, request: Publish<'_>) -> Result<VirtualEndpointHandle, Error> {
        let mut state = self.0.lock();
        let number = state.take_port_number();
        let own_name = request.endpoint.name().map(|name| name.as_str().to_owned());
        let name = own_name.unwrap_or_else(|| {
            let context = state.context.as_ref().expect("the client is open");
            context.settings().name.clone()
        });
        let protocol = request.endpoint.protocol();
        let identity = OsPortIdentity::Other(name.clone());
        let port =
            Port::new(number, identity, name, PortDirection::Bidirectional).with_protocol(protocol);
        state.published.push(port);
        state.inputs.retain(|(_, sink)| !sink.is_closed());
        state.inputs.push((number, request.input));
        let index = state.add_output(number, request.output);
        let output = TestOutput {
            system: self.0.clone(),
            index,
        };
        let endpoint = TestVirtualEndpoint {
            system: self.0.clone(),
            port: number,
        };
        Ok(VirtualEndpointHandle::new(number, endpoint, output))
    }

    fn close(&self) -> Result<(), Error> {
        let mut state = self.0.lock();
        // A context and a sink keep the client's state alive.
        let context = state.context.take();
        let inputs = std::mem::take(&mut state.inputs);
        drop(state);
        drop((context, inputs));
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

struct TestVirtualEndpoint {
    system: TestSystem,
    port: PortId,
}

impl fmt::Debug for TestVirtualEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TestVirtualEndpoint")
    }
}

impl VirtualEndpointInterface for TestVirtualEndpoint {
    fn close(&self) -> Result<(), Error> {
        self.release();
        Ok(())
    }

    fn release(&self) {
        let mut state = self.system.lock();
        state.published.retain(|port| port.id != self.port);
    }
}

struct TestOutput {
    system: TestSystem,
    /// Its index in the system's outputs.
    index: usize,
}

impl fmt::Debug for TestOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TestOutput")
    }
}

impl TestOutput {
    /// Takes `packets` for `at`, unless the port is full.
    fn take_packets(&self, at: Instant, packets: &[Ump]) -> bool {
        let mut state = self.system.lock();
        let port = state.outputs[self.index].port;
        if state.full_ports.contains(&port) {
            return false;
        }
        for &packet in packets {
            state.outputs[self.index].send_times.push(at);
            state
                .sent_packets
                .entry(port)
                .or_default()
                .push((at, packet));
            // One whose receiver is gone is forgotten.
            state
                .sent_receivers
                .retain(|(number, sender)| *number != port || sender.send((at, packet)).is_ok());
        }
        true
    }

    fn sink(&self) -> OutputSink {
        self.system.lock().outputs[self.index].sink.clone()
    }

    fn mark_closed(&self) {
        self.system.lock().outputs[self.index].is_open = false;
    }
}

impl OutputInterface for TestOutput {
    fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        let now = self.sink().now();
        if self.take_packets(now, packets) {
            Ok(())
        } else {
            Err(Error::WouldBlock { taken: 0 })
        }
    }

    fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        if self.take_packets(at, packets) {
            Ok(())
        } else {
            Err(TrySendError::Full(()))
        }
    }

    fn close(&self) -> Result<(), Error> {
        let sink = self.sink();
        let state = self.system.lock();
        let last = state.outputs[self.index].send_times.iter().max().copied();
        let context = state.context.clone();
        drop(state);
        if let (Some(last), Some(context)) = (last, context) {
            let wait = last.saturating_duration_since(sink.now());
            std::thread::sleep(wait.min(context.settings().close_timeout));
        }
        let now = sink.now();
        let state = self.system.lock();
        let times = state.outputs[self.index].send_times.iter();
        let later = times.filter(|&&time| time > now).count();
        drop(state);
        self.mark_closed();
        if later == 0 {
            return Ok(());
        }
        let unsent = Losses::lost(later as u64);
        sink.lose(unsent);
        Err(Error::timed_out("the scheduled packets").with_unsent(unsent))
    }

    fn release(&self) {
        self.mark_closed();
    }
}
