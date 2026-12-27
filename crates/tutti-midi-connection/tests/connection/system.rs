//! A MIDI system whose ports the test plugs in, unplugs and plays.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tutti_midi_connection::Ports;
use tutti_midi_connection::tutti_midi_os::custom::{
    ClientInterface, Context, InputHandle, InputInterface, InputSink, Listing, OpenInput,
    OpenOutput, OutputHandle,
};
use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
use tutti_midi_connection::tutti_midi_os::tutti_ump::discovery::Protocols;
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::Protocol;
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
    refused_count: usize,
    opened_count: usize,
    open_delay: Duration,
    close_delay: Duration,
    /// Whether each input ends as soon as it is open.
    is_flapping: bool,
    /// What a port sends while it is being opened.
    first_packet: Option<Ump>,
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
    pub(crate) fn count_refused(&self) -> usize {
        self.lock().refused_count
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
            system.refused_count += 1;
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

    fn open_output(&self, _: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        Err(Error::Unsupported("the test has no outputs"))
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
