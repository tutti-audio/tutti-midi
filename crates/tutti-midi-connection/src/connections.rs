//! What is connected, and the thread that opens and closes the ports.

use std::sync::OnceLock;
use std::time::Duration;

use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Client, Error, Input, Port, PortId};
use tutti_rt_lock::{Condvar, Mutex};
use tutti_rt_panic::catch;
use web_time::Instant;

use crate::input::{InputConfig, InputEvent};

/// The first wait before a port that failed is tried again, and the longest one.
const FIRST_RETRY_DELAY: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(8);

type OnEvent = Box<dyn FnMut(InputEvent) + Send>;

pub(crate) struct Connections {
    /// When the clock of the client was at zero.
    start: OnceLock<Instant>,
    /// The functions of the app run while this is locked, so that none runs after its connection
    /// is dropped. No port is opened or closed meanwhile, because the system can take long for it.
    inputs: Mutex<InputList>,
    progress: Mutex<Progress>,
    progress_changed: Condvar,
}

struct InputList {
    next_id: u64,
    connected: Vec<ConnectedInput>,
    /// The ports of dropped connections, for the thread to close.
    to_close: Vec<OpenInput>,
    /// Why the client failed.
    error: Option<Error>,
}

#[derive(Default)]
struct Progress {
    /// Whether the thread has something to look at.
    is_woken: bool,
    is_stopped: bool,
    /// Whether the system has listed its ports, or why it never will.
    ready: Option<Result<(), Error>>,
}

struct ConnectedInput {
    id: u64,
    config: InputConfig,
    on_event: OnEvent,
    open: Vec<OpenInput>,
    failed: Vec<FailedPort>,
    /// The packets that ports lost which are closed by now.
    lost_before: Losses,
    error: Option<Error>,
}

struct OpenInput {
    port: Port,
    input: Input,
}

/// A port that is there but does not work.
struct FailedPort {
    id: PortId,
    retry_delay: Duration,
    retry_at: Instant,
}

impl Connections {
    pub(crate) fn new() -> Self {
        Self {
            start: OnceLock::new(),
            inputs: Mutex::new(InputList {
                next_id: 0,
                connected: Vec::new(),
                to_close: Vec::new(),
                error: None,
            }),
            progress: Mutex::new(Progress::default()),
            progress_changed: Condvar::new(),
        }
    }

    pub(crate) fn set_start(&self, client: &Client) {
        let now = Instant::now();
        let age = Duration::from_micros(client.now().as_micros());
        // The clock of a computer that has just started can be younger than its age says.
        let _ = self.start.set(now.checked_sub(age).unwrap_or(now));
    }

    pub(crate) fn add_input(&self, config: InputConfig, on_event: OnEvent) -> u64 {
        let mut inputs = self.inputs.lock();
        let id = inputs.next_id;
        inputs.next_id += 1;
        let mut connected = ConnectedInput {
            id,
            config,
            on_event,
            open: Vec::new(),
            failed: Vec::new(),
            lost_before: Losses::default(),
            error: None,
        };
        if let Some(error) = inputs.error.clone() {
            connected.end(error);
        }
        inputs.connected.push(connected);
        drop(inputs);
        self.wake();
        id
    }

    pub(crate) fn remove_input(&self, id: u64) {
        let mut inputs = self.inputs.lock();
        let place = inputs.connected.iter().position(|input| input.id == id);
        let mut removed = place.map(|place| inputs.connected.swap_remove(place));
        if let Some(removed) = &mut removed {
            // The system can take long to close them.
            inputs.to_close.append(&mut removed.open);
        }
        drop(inputs);
        // What the app's function holds can run any code when it is dropped, so no lock is held.
        drop(removed);
        self.wake();
    }

    pub(crate) fn open_ports(&self, id: u64) -> Vec<Port> {
        let open_ports = |input: &ConnectedInput| {
            let ports = input.open.iter().map(|open| open.port.clone());
            ports.collect()
        };
        self.read_input(id, open_ports)
    }

    pub(crate) fn losses(&self, id: u64) -> Losses {
        self.read_input(id, |input| {
            let lost = input.open.iter().map(|open| open.input.losses());
            lost.fold(input.lost_before, |sum, losses| sum + losses)
        })
    }

    pub(crate) fn input_error(&self, id: u64) -> Option<Error> {
        self.read_input(id, |input| input.error.clone())
    }

    fn read_input<R>(&self, id: u64, read: impl FnOnce(&ConnectedInput) -> R) -> R {
        let inputs = self.inputs.lock();
        let input = inputs.connected.iter().find(|input| input.id == id);
        read(input.expect("a connection is removed when it is dropped"))
    }

    /// Gives the app what has arrived.
    pub(crate) fn read_inputs(&self) {
        // Before that, nothing is open.
        let Some(start) = self.start.get() else {
            return;
        };
        for connected in &mut self.inputs.lock().connected {
            connected.read(*start);
        }
    }

    /// Lets the thread look at the ports.
    pub(crate) fn wake(&self) {
        self.progress.lock().is_woken = true;
        self.progress_changed.notify_all();
    }

    pub(crate) fn stop(&self) {
        self.progress.lock().is_stopped = true;
        self.progress_changed.notify_all();
    }

    pub(crate) fn wait_until_ready(&self, timeout: Duration) -> Result<(), Error> {
        let progress = self.progress.lock();
        let (progress, _) =
            self.progress_changed
                .wait_timeout_while(progress, timeout, |progress| progress.ready.is_none());
        let timed_out = || Err(Error::timed_out("the list of ports"));
        progress.ready.clone().unwrap_or_else(timed_out)
    }

    fn set_ready(&self, ready: Result<(), Error>) {
        self.progress.lock().ready.get_or_insert(ready);
        self.progress_changed.notify_all();
    }

    /// Opens and closes ports until it is stopped or the system fails.
    pub(crate) fn run(&self, client: &Client) {
        loop {
            while let Some(event) = client.next_event() {
                if event == tutti_midi_os::Event::Ready {
                    self.set_ready(Ok(()));
                }
            }
            if let Some(error) = client.error() {
                self.end(&error);
                self.set_ready(Err(error));
                return;
            }
            let next_retry = self.update_ports(client);
            if self.wait_for_change(next_retry) {
                self.close_dropped();
                return;
            }
        }
    }

    /// Closes the ports of dropped connections.
    fn close_dropped(&self) {
        let to_close = std::mem::take(&mut self.inputs.lock().to_close);
        drop(to_close);
    }

    /// Waits until there is something to do, and returns whether that is to stop.
    fn wait_for_change(&self, next_retry: Option<Instant>) -> bool {
        let progress = self.progress.lock();
        let is_idle = |progress: &mut Progress| !progress.is_woken && !progress.is_stopped;
        let mut progress = match next_retry {
            Some(at) => {
                let timeout = at.saturating_duration_since(Instant::now());
                let waited = self
                    .progress_changed
                    .wait_timeout_while(progress, timeout, is_idle);
                waited.0
            }
            None => self.progress_changed.wait_while(progress, is_idle),
        };
        progress.is_woken = false;
        progress.is_stopped
    }

    /// Closes the ports that are gone and opens those that are missing. Returns when to try one
    /// again that failed.
    fn update_ports(&self, client: &Client) -> Option<Instant> {
        // First, as some ports can be open only once.
        self.close_dropped();
        let start = *self.start.get().expect("it is set before the thread runs");
        let mut ports = client.ports();
        ports.retain(|port| port.direction.is_input());
        let mut closed = Vec::new();
        let mut to_open = Vec::new();
        for connected in &mut self.inputs.lock().connected {
            let wanted = connected.find_wanted(&ports);
            closed.append(&mut connected.close_ports(&wanted, start));
            let missing = connected.find_missing(&wanted);
            to_open.extend(missing.map(|port| (connected.id, port.clone())));
        }
        drop(closed);
        for (id, port) in to_open {
            let opened = client.open_input(&port);
            if client.error().is_some() {
                // The next look at the client ends all connections, and says why.
                break;
            }
            let mut opened = Some(opened);
            let mut inputs = self.inputs.lock();
            // Without a connection by now, the port is closed again, after the lock is released.
            if let Some(connected) = inputs.connected.iter_mut().find(|input| input.id == id) {
                connected.add_port(port, opened.take().expect("it is taken once"), start);
            }
            drop(inputs);
        }
        let inputs = self.inputs.lock();
        let failed = inputs.connected.iter().flat_map(|input| &input.failed);
        failed.map(|port| port.retry_at).min()
    }

    /// Ends all connections because the system has failed.
    fn end(&self, error: &Error) {
        self.close_dropped();
        let mut closed = Vec::new();
        let mut inputs = self.inputs.lock();
        inputs.error = Some(error.clone());
        for connected in &mut inputs.connected {
            for open in std::mem::take(&mut connected.open) {
                connected.lost_before += open.input.losses();
                connected.send(InputEvent::Closed {
                    port: open.port.clone(),
                    error: Some(error.clone()),
                });
                closed.push(open);
            }
            connected.end(error.clone());
        }
        drop(inputs);
        drop(closed);
    }
}

impl ConnectedInput {
    /// Calls the app's function, unless the connection has ended.
    fn send(&mut self, event: InputEvent) {
        if self.error.is_none() && catch(|| (self.on_event)(event)).is_err() {
            // The thread closes the ports: this can be a thread of the system.
            self.error = Some(Error::Panicked);
        }
    }

    fn end(&mut self, error: Error) {
        self.send(InputEvent::Ended(error.clone()));
        self.error.get_or_insert(error);
        self.failed.clear();
    }

    /// Gives the app what has arrived. `start` is when the clock of the client was at zero.
    fn read(&mut self, start: Instant) {
        for place in 0..self.open.len() {
            while let Some(arrival) = self.open[place].input.next_event() {
                let age = Duration::from_micros(arrival.arrived_at.as_micros());
                self.send(InputEvent::Received {
                    port: self.open[place].port.id,
                    packet: arrival.ump,
                    at: start + age,
                });
            }
        }
    }

    /// Returns which of `ports` have to be open.
    fn find_wanted<'a>(&self, ports: &'a [Port]) -> Vec<&'a Port> {
        if self.error.is_some() {
            return Vec::new();
        }
        let Some(identity) = &self.config.port else {
            return ports.iter().collect();
        };
        let mut same: Vec<_> = ports
            .iter()
            .filter(|port| port.identity == *identity)
            .collect();
        // Of equal devices, the one that is open stays.
        let is_open = |port: &&Port| self.open.iter().any(|open| open.port.id == port.id);
        let place = same.iter().position(is_open).unwrap_or(0);
        same.drain(..).skip(place).take(1).collect()
    }

    /// Takes out the ports that are not wanted or do not work.
    fn close_ports(&mut self, wanted: &[&Port], start: Instant) -> Vec<OpenInput> {
        // What came before the end belongs to the port.
        self.read(start);
        let is_wanted = |open: &OpenInput| {
            let same = wanted.iter().find(|port| port.id == open.port.id);
            // A port in another version of MIDI has to be opened again.
            same.is_some_and(|port| port.protocol == open.input.protocol())
        };
        let has_ended = |open: &mut OpenInput| !is_wanted(open) || open.input.is_closed();
        let closed: Vec<_> = self.open.extract_if(.., has_ended).collect();
        self.failed
            .retain(|failed| wanted.iter().any(|port| port.id == failed.id));
        for open in &closed {
            self.lost_before += open.input.losses();
            // One that is not found is gone, and what has its id now is another device.
            let is_gone = |error: &Error| !is_wanted(open) || matches!(error, Error::NotFound(_));
            let error = open.input.error().filter(|error| !is_gone(error));
            if error.is_some() {
                self.delay_retry(open.port.id);
            }
            self.send(InputEvent::Closed {
                port: open.port.clone(),
                error,
            });
        }
        closed
    }

    /// Returns which of the `wanted` ports are not open and can be tried now.
    fn find_missing<'a>(&self, wanted: &[&'a Port]) -> impl Iterator<Item = &'a Port> {
        let now = Instant::now();
        let is_open = |port: &Port| self.open.iter().any(|open| open.port.id == port.id);
        let has_to_wait = |port: &Port| {
            let mut failed = self.failed.iter();
            failed.any(|failed| failed.id == port.id && failed.retry_at > now)
        };
        let missing = wanted
            .iter()
            .filter(|port| !is_open(port) && !has_to_wait(port));
        missing.copied().collect::<Vec<_>>().into_iter()
    }

    fn add_port(&mut self, port: Port, opened: Result<Input, Error>, start: Instant) {
        match opened {
            Ok(input) => {
                self.failed.retain(|failed| failed.id != port.id);
                self.open.push(OpenInput {
                    port: port.clone(),
                    input,
                });
                self.send(InputEvent::Opened(port));
                // The system may have delivered since before it was in the list.
                self.read(start);
            }
            Err(error) => {
                let is_first = self.delay_retry(port.id);
                // One that is not found has just been unplugged.
                if is_first && !matches!(error, Error::NotFound(_)) {
                    self.send(InputEvent::Refused { port, error });
                }
            }
        }
    }

    /// Sets when the port is tried again. Returns whether it has not failed before.
    fn delay_retry(&mut self, id: PortId) -> bool {
        let now = Instant::now();
        if let Some(failed) = self.failed.iter_mut().find(|failed| failed.id == id) {
            failed.retry_delay = (failed.retry_delay * 2).min(MAX_RETRY_DELAY);
            failed.retry_at = now + failed.retry_delay;
            return false;
        }
        self.failed.push(FailedPort {
            id,
            retry_delay: FIRST_RETRY_DELAY,
            retry_at: now + FIRST_RETRY_DELAY,
        });
        true
    }
}
