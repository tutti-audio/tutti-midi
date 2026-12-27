//! What is connected, and the thread that opens and closes the ports.

use std::sync::{OnceLock, Weak};
use std::time::Duration;

use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Client, Error, Event, Input, Port};
use tutti_rt_lock::{Condvar, Mutex};
use tutti_rt_panic::catch;
use web_time::Instant;

use crate::input::{InputConfig, InputEvent};

/// The second wait before a port that failed is tried again, and the longest one. The first is
/// the same, or none if the port was gone for a moment.
const RETRY_DELAY: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(8);

type OnEvent = Box<dyn FnMut(InputEvent) + Send>;

pub(crate) struct Connections {
    /// The client, and when its clock was at zero. It is weak because the client holds the function
    /// that uses this.
    client: OnceLock<(Weak<Client>, Instant)>,
    /// The functions of the app run while this is locked, so that none runs after its connection
    /// is dropped. No port is opened or closed meanwhile, because the system can take long for it.
    inputs: Mutex<PortsAndConnections>,
    progress: Mutex<Progress>,
    progress_changed: Condvar,
}

#[derive(Default)]
struct PortsAndConnections {
    next_id: u64,
    connected: Vec<ConnectedInput>,
    /// Each port once, for all connections that want it. Some systems open a port only once.
    open: Vec<OpenInput>,
    failed: Vec<FailedPort>,
}

#[derive(Default)]
struct Progress {
    /// Whether the thread has something to look at.
    is_woken: bool,
    is_stopped: bool,
    has_ended: bool,
    /// Whether the system has listed its ports, or why it never will.
    ready: Option<Result<(), Error>>,
}

struct ConnectedInput {
    id: u64,
    config: InputConfig,
    on_event: OnEvent,
    /// The open ports that it has been told of.
    open: Vec<ConnectedPort>,
    /// The ports that could not be opened, of which it has been told, and why.
    refused: Vec<(Port, Error)>,
    /// The packets lost, of which it has been told.
    losses: Losses,
    error: Option<Error>,
}

struct ConnectedPort {
    port: Port,
    /// What the port had lost when the connection was last told, or before it knew of the port.
    known_losses: Losses,
}

struct OpenInput {
    port: Port,
    input: Input,
    opened_at: Instant,
    /// Whether no connection has been told of it yet.
    is_new: bool,
}

/// A port that is there and did not work.
struct FailedPort {
    port: Port,
    retry_delay: Duration,
    retry_at: Instant,
    /// Why it could not be opened, until it is.
    refusal: Option<Error>,
}

/// Returns when to try the port again, or `None` if it did not fail.
fn find_retry(failed: &[FailedPort], port: &Port) -> Option<Instant> {
    let mut failed = failed.iter();
    let failed = failed.find(|failed| is_same(&failed.port, port));
    failed.map(|failed| failed.retry_at)
}

/// Whether both are the same device under the same number.
fn is_same(port: &Port, other: &Port) -> bool {
    port.id == other.id && port.identity == other.identity
}

impl Connections {
    pub(crate) fn new() -> Self {
        Self {
            client: OnceLock::new(),
            inputs: Mutex::new(PortsAndConnections::default()),
            progress: Mutex::new(Progress::default()),
            progress_changed: Condvar::new(),
        }
    }

    pub(crate) fn set_client(&self, client: Weak<Client>, start: Instant) {
        let _ = self.client.set((client, start));
    }

    pub(crate) fn add_input(&self, config: InputConfig, on_event: OnEvent) -> u64 {
        let mut inputs = self.inputs.lock();
        let id = inputs.next_id;
        inputs.next_id += 1;
        inputs.connected.push(ConnectedInput {
            id,
            config,
            on_event,
            open: Vec::new(),
            refused: Vec::new(),
            losses: Losses::ZERO,
            error: None,
        });
        drop(inputs);
        self.wake();
        id
    }

    pub(crate) fn remove_input(&self, id: u64) {
        let mut inputs = self.inputs.lock();
        let index = inputs.connected.iter().position(|input| input.id == id);
        let removed = index.map(|index| inputs.connected.swap_remove(index));
        drop(inputs);
        // What the app's function holds can run any code when it is dropped, so no lock is held.
        drop(removed);
        self.wake();
    }

    pub(crate) fn open_ports(&self, id: u64) -> Vec<Port> {
        self.read_input(id, |input| {
            let ports = input.open.iter().map(|open| open.port.clone());
            ports.collect()
        })
    }

    pub(crate) fn refused_ports(&self, id: u64) -> Vec<(Port, Error)> {
        self.read_input(id, |input| input.refused.clone())
    }

    pub(crate) fn losses(&self, id: u64) -> Losses {
        self.read_input(id, |input| input.losses)
    }

    pub(crate) fn input_error(&self, id: u64) -> Option<Error> {
        self.read_input(id, |input| input.error.clone())
    }

    fn read_input<R>(&self, id: u64, read: impl FnOnce(&ConnectedInput) -> R) -> R {
        let inputs = self.inputs.lock();
        let input = inputs.connected.iter().find(|input| input.id == id);
        let input = input.expect("a connection is removed when it is dropped");
        read(input)
    }

    /// Gives the app what has arrived. The client calls it when something has.
    ///
    /// It wakes the thread only for more than packets, as those can come all the time.
    pub(crate) fn read_client(&self) {
        // Before that, nothing is open, and the thread looks at the client first.
        let Some((client, start)) = self.client.get() else {
            return;
        };
        let has_events = client
            .upgrade()
            .is_some_and(|client| self.take_events(&client));
        let mut inputs = self.inputs.lock();
        let must_close = inputs.read_all(*start);
        drop(inputs);
        if has_events || must_close {
            self.wake();
        }
    }

    /// Takes the events of the client, and returns whether the thread has to look at it.
    fn take_events(&self, client: &Client) -> bool {
        let mut has_events = false;
        while let Some(event) = client.next_event() {
            has_events = true;
            if event == Event::Ready {
                self.set_ready(Ok(()));
            }
        }
        has_events || client.error().is_some()
    }

    /// Lets the thread look at the ports.
    fn wake(&self) {
        self.progress.lock().is_woken = true;
        self.progress_changed.notify_all();
    }

    /// Stops the thread, and waits until it has closed the ports, for at most `timeout`.
    pub(crate) fn stop(&self, timeout: Duration) {
        let mut progress = self.progress.lock();
        progress.is_stopped = true;
        self.progress_changed.notify_all();
        let is_running = |progress: &mut Progress| !progress.has_ended;
        let waited = self
            .progress_changed
            .wait_timeout_while(progress, timeout, is_running);
        drop(waited);
    }

    /// Says that the thread holds nothing any more.
    pub(crate) fn set_ended(&self) {
        self.progress.lock().has_ended = true;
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

    /// Opens and closes ports until it is stopped.
    pub(crate) fn run(&self, client: &Client) {
        let (_, start) = self.client.get().expect("it is set before the thread runs");
        loop {
            self.take_events(client);
            let ports = client.ports();
            if !ports.is_empty() {
                // `Ready` is lost if the client's queue is too short for all events before it.
                self.set_ready(Ok(()));
            }
            // After the ports, so that a failure in between is seen.
            let next_update = if let Some(error) = client.error() {
                self.end(&error, *start);
                self.set_ready(Err(error));
                None
            } else {
                self.update_ports(client, ports, *start)
            };
            if self.wait_for_change(next_update) {
                let open = std::mem::take(&mut self.inputs.lock().open);
                drop(open);
                return;
            }
        }
    }

    /// Waits until there is something to do, and returns whether that is to stop.
    fn wait_for_change(&self, next_update: Option<Instant>) -> bool {
        let progress = self.progress.lock();
        let is_idle = |progress: &mut Progress| !progress.is_woken && !progress.is_stopped;
        let mut progress = match next_update {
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

    /// Closes the ports that are gone and opens those that are missing. Returns when to look
    /// again, if nothing changes before.
    fn update_ports(
        &self,
        client: &Client,
        mut ports: Vec<Port>,
        start: Instant,
    ) -> Option<Instant> {
        ports.retain(|port| port.direction.is_input());
        let mut inputs = self.inputs.lock();
        let closed = inputs.close_ports(&ports, start);
        let to_open = inputs.find_missing(&ports);
        drop(inputs);
        // The old ones first, and not under the lock.
        drop(closed);
        for port in to_open {
            if self.progress.lock().is_stopped {
                return None;
            }
            let opened = catch(|| client.open_input(&port)).unwrap_or(Err(Error::Panicked));
            if client.error().is_some() {
                // The next look at the client ends all connections, and says why.
                return Some(Instant::now());
            }
            if opened.is_ok() && !client.ports().iter().any(|listed| is_same(listed, &port)) {
                // Its number belongs to another device by now, and that one was opened. The change
                // of the list wakes the thread again.
                drop(opened);
                continue;
            }
            let mut inputs = self.inputs.lock();
            match opened {
                Ok(input) => inputs.add_open(port, input),
                Err(error) => inputs.add_failure(&port, Some(error)),
            }
            inputs.tell_connections(&ports, start);
            // The next port can take long to open.
            inputs.read_all(start);
        }
        let mut inputs = self.inputs.lock();
        inputs.tell_connections(&ports, start);
        // The system may have delivered since before the port was in the list, without a call that
        // could read it. Or a function has panicked in the meantime.
        if inputs.read_all(start) {
            return Some(Instant::now());
        }
        inputs.next_retry(&ports)
    }

    /// Ends all connections because the system has failed.
    fn end(&self, error: &Error, start: Instant) {
        let mut inputs = self.inputs.lock();
        let closed = inputs.close_ports(&[], start);
        for connected in &mut inputs.connected {
            connected.send(InputEvent::Ended(error.clone()));
            connected.error.get_or_insert_with(|| error.clone());
        }
        drop(inputs);
        drop(closed);
    }
}

impl PortsAndConnections {
    /// Gives the app what has arrived. Returns whether the thread has something to close. `start`
    /// is when the clock of the client was at zero.
    fn read_all(&mut self, start: Instant) -> bool {
        for open in &self.open {
            open.read(&mut self.connected, start);
        }
        let is_unwanted = |open: &OpenInput| {
            !self
                .connected
                .iter()
                .any(|input| input.is_listening_to(open))
        };
        let mut open = self.open.iter();
        let has_unused_port = open.any(|open| open.input.is_closed() || is_unwanted(open));
        let mut connected = self.connected.iter();
        has_unused_port || connected.any(|input| input.error.is_some() && !input.open.is_empty())
    }

    /// Takes out the ports that no connection wants, or that do not work.
    fn close_ports(&mut self, ports: &[Port], start: Instant) -> Vec<OpenInput> {
        for connected in &mut self.connected {
            if connected.error.is_some() {
                connected.open.clear();
            }
            let is_listed = |port: &Port| ports.iter().any(|listed| is_same(listed, port));
            connected.refused.retain(|(port, _)| is_listed(port));
        }
        let all_open = std::mem::take(&mut self.open);
        let has_taker = |port: &Port| {
            let mut connected = self.connected.iter();
            connected.any(|input| {
                let wanted = input.find_wanted(ports, &all_open, &self.failed);
                wanted.contains(&port)
            })
        };
        let is_wanted = |open: &OpenInput| {
            let listed = ports.iter().find(|port| is_same(port, &open.port));
            // A port in another version of MIDI has to be opened again.
            listed.is_some_and(|port| port.protocol == open.input.protocol() && has_taker(port))
        };
        let kept = all_open.iter();
        let kept: Vec<_> = kept
            .map(|open| !open.input.is_closed() && is_wanted(open))
            .collect();
        let mut closed = Vec::new();
        for (open, is_kept) in all_open.into_iter().zip(kept) {
            if is_kept {
                self.open.push(open);
            } else {
                closed.push(open);
            }
        }
        // A port that is gone, or that nobody asks for any more, starts anew.
        self.failed.retain(|failed| {
            let mut connected = self.connected.iter();
            ports.iter().any(|port| is_same(port, &failed.port))
                && connected.any(|input| input.error.is_none() && input.accepts(&failed.port))
        });
        for open in &closed {
            // What came before the end belongs to the port.
            open.read(&mut self.connected, start);
            let is_listed = ports.iter().any(|port| is_same(port, &open.port));
            let failure = open.input.error();
            if let Some(failure) = failure.as_ref().filter(|_| is_listed) {
                if open.opened_at.elapsed() > MAX_RETRY_DELAY {
                    // It has worked for long enough to begin with short waits again.
                    self.failed
                        .retain(|failed| !is_same(&failed.port, &open.port));
                }
                // One that is gone for a moment is tried at once.
                let is_gone = matches!(failure, Error::NotFound(_));
                self.add_failure(&open.port, None);
                if let Some(failed) = self.failed.last_mut().filter(|_| is_gone)
                    && failed.retry_delay == RETRY_DELAY
                {
                    failed.retry_at = Instant::now();
                }
            }
            let failure = failure.filter(|error| !matches!(error, Error::NotFound(_)));
            for connected in &mut self.connected {
                connected.close(open, failure.as_ref());
            }
        }
        closed
    }

    /// Returns the ports to open now.
    fn find_missing(&self, ports: &[Port]) -> Vec<Port> {
        let now = Instant::now();
        let has_to_wait = |port: &Port| find_retry(&self.failed, port) > Some(now);
        let mut missing: Vec<Port> = Vec::new();
        for connected in &self.connected {
            for port in connected.find_wanted(ports, &self.open, &self.failed) {
                let is_open = self.open.iter().any(|open| is_same(&open.port, port));
                if !is_open && !has_to_wait(port) && !missing.contains(port) {
                    missing.push(port.clone());
                }
            }
        }
        missing
    }

    /// Returns when a port has to be tried again.
    fn next_retry(&self, ports: &[Port]) -> Option<Instant> {
        let is_open = |port: &Port| self.open.iter().any(|open| is_same(&open.port, port));
        let wanted = self.connected.iter();
        let wanted = wanted.flat_map(|input| input.find_wanted(ports, &self.open, &self.failed));
        let missing = wanted.filter(|port| !is_open(port));
        // One that has not failed is wanted since another failed, and is tried at once.
        missing
            .map(|port| find_retry(&self.failed, port).unwrap_or_else(Instant::now))
            .min()
    }

    fn add_open(&mut self, port: Port, input: Input) {
        let mut failed = self.failed.iter_mut();
        if let Some(failed) = failed.find(|failed| is_same(&failed.port, &port)) {
            failed.refusal = None;
        }
        self.open.push(OpenInput {
            port,
            input,
            opened_at: Instant::now(),
            is_new: true,
        });
    }

    /// Remembers that the port failed, and when to try it again. It is the last one then.
    fn add_failure(&mut self, port: &Port, refusal: Option<Error>) {
        let index = self
            .failed
            .iter()
            .position(|failed| is_same(&failed.port, port));
        let old_delay = index.map(|index| self.failed.remove(index).retry_delay);
        let retry_delay = old_delay.map_or(RETRY_DELAY, |delay| (delay * 2).min(MAX_RETRY_DELAY));
        self.failed.push(FailedPort {
            port: port.clone(),
            retry_delay,
            retry_at: Instant::now() + retry_delay,
            // One that is not found has just been unplugged.
            refusal: refusal.filter(|error| !matches!(error, Error::NotFound(_))),
        });
    }

    /// Tells each connection of the ports that it wants, and does not know to be open or refused.
    fn tell_connections(&mut self, ports: &[Port], start: Instant) {
        for open_index in 0..self.open.len() {
            let is_new = std::mem::take(&mut self.open[open_index].is_new);
            for index in 0..self.connected.len() {
                let open = &self.open[open_index];
                let connected = &self.connected[index];
                let wanted = connected.find_wanted(ports, &self.open, &self.failed);
                let is_wanted = wanted.iter().any(|port| is_same(port, &open.port));
                if !is_wanted || connected.is_listening_to(open) {
                    continue;
                }
                let known_losses = if is_new {
                    Losses::ZERO
                } else {
                    // What came before is not for this connection.
                    open.read(&mut self.connected, start)
                };
                self.connected[index].open(open, known_losses);
            }
        }
        for failed in &self.failed {
            let Some(error) = &failed.refusal else {
                continue;
            };
            for connected in &mut self.connected {
                // One that has found another device does not try this one any more.
                let has_found = connected.config.port.is_some() && !connected.open.is_empty();
                if connected.accepts(&failed.port) && !has_found {
                    connected.refuse(&failed.port, error);
                }
            }
        }
    }
}

impl OpenInput {
    /// Gives what has arrived to the connections that know of the port, and returns the losses that
    /// they know of now.
    fn read(&self, connected: &mut [ConnectedInput], start: Instant) -> Losses {
        // What was lost by now came after what is in the queue. What is lost from now on is told the
        // next time, because more can be in the queue before it.
        let losses = self.input.losses();
        while let Some(arrival) = self.input.next_event() {
            let age = Duration::from_micros(arrival.arrived_at.as_micros());
            for connected in connected
                .iter_mut()
                .filter(|input| input.is_listening_to(self))
            {
                connected.send(InputEvent::Received {
                    port: self.port.id,
                    packet: arrival.ump,
                    at: start + age,
                });
            }
        }

        for connected in connected {
            if connected.is_listening_to(self) {
                connected.report_losses(&self.port, losses);
            }
        }
        losses
    }
}

impl ConnectedInput {
    /// Calls the app's function, unless the connection has ended.
    fn send(&mut self, event: InputEvent) {
        if self.error.is_none() && catch(|| (self.on_event)(event)).is_err() {
            // The thread closes the ports that no other connection wants.
            self.error = Some(Error::Panicked);
        }
    }

    /// Whether it has been told that the port is open, and still takes what comes.
    fn is_listening_to(&self, open: &OpenInput) -> bool {
        let mut known = self.open.iter();
        self.error.is_none() && known.any(|known| is_same(&known.port, &open.port))
    }

    /// Tells how much the port has lost in total, if it is more than before.
    fn report_losses(&mut self, port: &Port, total: Losses) {
        let mut open = self.open.iter_mut();
        let Some(open) = open.find(|open| is_same(&open.port, port)) else {
            return;
        };
        let losses = total.saturating_sub(open.known_losses);
        open.known_losses = total;
        if losses != Losses::ZERO {
            self.losses += losses;
            self.send(InputEvent::Lost {
                port: port.id,
                losses,
            });
        }
    }

    /// Whether its configuration allows the port.
    fn accepts(&self, port: &Port) -> bool {
        let chosen = self.config.port.as_ref();
        chosen.is_none_or(|identity| *identity == port.identity)
    }

    /// Returns which of `ports` have to be open for it.
    fn find_wanted<'a>(
        &self,
        ports: &'a [Port],
        open: &[OpenInput],
        failed: &[FailedPort],
    ) -> Vec<&'a Port> {
        if self.error.is_some() {
            return Vec::new();
        }
        let mut wanted: Vec<_> = ports.iter().filter(|port| self.accepts(port)).collect();
        if self.config.port.is_some() {
            // Of equal devices, the one that is open stays. Else it is one that another connection
            // has, or the next to try. One that has not failed comes first.
            let is_known = |port: &Port| self.open.iter().any(|known| is_same(&known.port, port));
            let is_open = |port: &Port| {
                let mut open = open.iter();
                open.any(|open| !open.input.is_closed() && is_same(&open.port, port))
            };
            let best = wanted
                .iter()
                .copied()
                .min_by_key(|port| (!is_known(port), !is_open(port), find_retry(failed, port)));
            wanted.clear();
            wanted.extend(best);
        }
        wanted
    }

    fn open(&mut self, open: &OpenInput, known_losses: Losses) {
        let is_only_one = self.config.port.is_some();
        self.refused
            .retain(|(port, _)| !is_only_one && !is_same(port, &open.port));
        self.open.push(ConnectedPort {
            port: open.port.clone(),
            known_losses,
        });
        self.send(InputEvent::Opened(open.port.clone()));
    }

    fn refuse(&mut self, port: &Port, error: &Error) {
        if !self
            .refused
            .iter()
            .any(|(refused, _)| is_same(refused, port))
        {
            self.refused.push((port.clone(), error.clone()));
            self.send(InputEvent::Refused {
                port: port.clone(),
                error: error.clone(),
            });
        }
    }

    /// Says that the port is closed, if it was open for this connection.
    fn close(&mut self, closed: &OpenInput, error: Option<&Error>) {
        let mut open = self.open.iter();
        let Some(index) = open.position(|open| is_same(&open.port, &closed.port)) else {
            return;
        };
        let known = self.open.remove(index);

        self.send(InputEvent::Closed {
            port: known.port,
            error: error.cloned(),
        });
    }
}
