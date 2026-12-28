//! What is particular to outputs: sending, and closing without losing what was sent.
//!
//! Sending takes no lock that stays locked while a port is opened or closed, or while a function of
//! the app runs. A connection sends through its [`SendRoute`], which the thread of `Ports` points
//! at the open port.
//!
//! A route keeps a [`Record`] of what it has sent and not ended, and sends the ends itself: see
//! [`OpenRoute::send_note_ends`]. Its lock is taken after the lock of the outputs, never before.

use super::offset_time;
use crate::page_local::PageLocal;
use std::cell::Cell;
use std::sync::mpsc::TrySendError;
use std::sync::{Arc, Weak};
use tutti_midi_os::tutti_units::Seconds;

use tutti_midi_os::tutti_midi_time::Clock;
use tutti_midi_os::tutti_ump;
use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::sender::Record;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_ump::translation::Translation;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::virtual_endpoint::Sender;
use tutti_midi_os::{Client, Error, Output, Port, PortDirection, SavedPort};
use tutti_rt_lock::{Mutex, RwLock};
use web_time::Instant;

use super::ConnectionCell;
use super::Connections;
use super::note_end_retry::NoteEndRetry;
use super::ports_and_connections::{ConnectionEntry, PortKind, PortsAndConnections};
use crate::output::{OutputConfig, OutputEvent};

/// The most notes that a connection keeps, to end them: more than 128 keys on 8 channels at once.
/// Its record takes about 26 KiB.
const MAX_SOUNDING_NOTES: usize = 1024;

thread_local! {
    static IS_SENDING: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread is in the middle of sending to a port.
pub(super) fn is_sending() -> bool {
    IS_SENDING.get()
}

/// Marks this thread as sending until it is dropped.
struct SendingGuard {
    was_sending: bool,
}

impl SendingGuard {
    fn new() -> Self {
        Self {
            was_sending: IS_SENDING.replace(true),
        }
    }
}

impl Drop for SendingGuard {
    fn drop(&mut self) {
        IS_SENDING.set(self.was_sending);
    }
}

/// Calls `call`, and only notes what the system reports on this thread meanwhile, so that no
/// function of the app is called from inside it.
pub(crate) fn call_without_functions<R>(call: impl FnOnce() -> R) -> R {
    let _mark = SendingGuard::new();
    call()
}

/// What the packets of a route go to.
pub(super) enum Destination {
    /// A port of the system.
    Port(Output),
    /// Those who read a virtual port of the program.
    Virtual(Sender),
}

impl Destination {
    fn send_at(
        &self,
        at: tutti_ump::Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        match self {
            Self::Port(output) => output.send_at(at, packets),
            Self::Virtual(sender) => sender.send_at(at, packets),
        }
    }

    fn takes(&self, packet: Ump) -> bool {
        match self {
            Self::Port(output) => output.takes(packet),
            Self::Virtual(sender) => sender.takes(packet),
        }
    }

    fn unsent(&self) -> Losses {
        match self {
            Self::Port(output) => output.unsent(),
            Self::Virtual(sender) => sender.unsent(),
        }
    }

    fn is_closed(&self) -> bool {
        match self {
            Self::Port(output) => output.is_closed(),
            Self::Virtual(sender) => sender.is_closed(),
        }
    }

    fn error(&self) -> Option<Error> {
        match self {
            Self::Port(output) => output.error(),
            Self::Virtual(sender) => sender.error(),
        }
    }
}

/// A port open for output, which senders and the thread of `Ports` share.
pub(crate) struct OutputPort {
    /// Empty once it is taken to be closed. Only that writes, so that senders do not wait for
    /// each other.
    output: RwLock<Option<PageLocal<Destination>>>,
    /// What it had not sent when that was read last, for a thread that cannot read it.
    last_unsent: Mutex<Losses>,
    protocol: Option<Protocol>,
    /// The clock of the client.
    clock: Clock,
}

impl OutputPort {
    pub(super) fn new(destination: Destination, protocol: Option<Protocol>, clock: Clock) -> Self {
        Self {
            output: RwLock::new(Some(PageLocal::new(destination))),
            last_unsent: Mutex::new(Losses::ZERO),
            protocol,
            clock,
        }
    }

    fn take(&self) -> Option<Destination> {
        self.output.write().take()?.into_inner()
    }

    /// Whether it has ended and has not been taken to be closed.
    fn is_closed(&self) -> bool {
        let output = self.output.read();
        output
            .as_ref()
            .and_then(|output| output.with(Destination::is_closed))
            .unwrap_or(false)
    }

    fn unsent_losses(&self) -> Losses {
        let output = self.output.read();
        let Some(output) = output.as_ref() else {
            return Losses::ZERO;
        };
        let mut last_unsent = self.last_unsent.lock();
        if let Some(unsent) = output.with(Destination::unsent) {
            *last_unsent = unsent;
        }
        *last_unsent
    }
}

/// The open output ports, for the system's threads to see when one has failed.
#[derive(Default)]
pub(super) struct OpenOutputPorts(Mutex<Vec<Weak<OutputPort>>>);

impl OpenOutputPorts {
    fn add(&self, port: &Arc<OutputPort>) {
        let mut ports = self.0.lock();
        ports.retain(|port| port.strong_count() > 0);
        ports.push(Arc::downgrade(port));
    }

    pub(super) fn has_closed_port(&self) -> bool {
        let ports = self.0.lock();
        ports.iter().filter_map(Weak::upgrade).any(|port| {
            // The thread has the lock only to close the port, and looks at the others after that.
            let output = port.output.try_read();
            output.is_some_and(|output| {
                let output = output.as_ref();
                output.and_then(|output| output.with(Destination::is_closed)) == Some(true)
            })
        })
    }
}

/// Which of what a route has sent and not ended it ends.
#[derive(Clone, Copy)]
enum Ends {
    /// Every note and pedal.
    All,
    /// Those whose end has been refused.
    Waiting,
}

/// Where an output connection sends now.
pub(crate) struct SendRoute {
    pub(crate) cell: Arc<ConnectionCell<OutputConfig>>,
    open: Mutex<OpenRoute>,
}

pub(super) struct OpenRoute {
    port: Option<Arc<OutputPort>>,
    /// What the port had not sent before the connection knew of it.
    known_unsent: Losses,
    /// What the ports before this one did not send, and the ends that were given up.
    earlier_losses: Losses,
    /// What was sent to the port and has not ended.
    sounding_notes: Record,
    /// The latest time of what the port has taken.
    latest_send_time: Option<tutti_ump::Instant>,
    /// The time of the latest ends. Nothing is sent before it, or an end of an old note could
    /// stop a new one.
    note_ends_time: Option<tutti_ump::Instant>,
    /// The offset of the latest packets, and the time before which none goes since it changed:
    /// that of the latest one that was taken before.
    latency_offset: Seconds,
    offset_change_time: Option<tutti_ump::Instant>,
    note_end_retry: NoteEndRetry,
    /// For a route that stays for a port that was left: the route of the connection, which counts
    /// what this one gives up.
    live_route: Option<Arc<SendRoute>>,
}

impl Default for OpenRoute {
    fn default() -> Self {
        Self {
            port: None,
            known_unsent: Losses::ZERO,
            earlier_losses: Losses::ZERO,
            sounding_notes: Record::new(MAX_SOUNDING_NOTES),
            latest_send_time: None,
            note_ends_time: None,
            latency_offset: Seconds::ZERO,
            offset_change_time: None,
            note_end_retry: NoteEndRetry::default(),
            live_route: None,
        }
    }
}

impl OpenRoute {
    /// Creates the route of a virtual port, which it has as long as it sends.
    pub(super) fn to(port: OutputPort) -> Self {
        Self {
            port: Some(Arc::new(port)),
            ..Self::default()
        }
    }

    pub(super) fn losses(&self) -> Losses {
        let mut losses = self.earlier_losses;
        if let Some(port) = &self.port {
            losses += port.unsent_losses().saturating_sub(self.known_unsent);
        }
        losses
    }

    pub(super) fn count_lost(&mut self, count: usize) {
        self.earlier_losses += Losses::lost(count as u64);
    }

    pub(super) fn is_port_closed(&self) -> bool {
        self.port.as_ref().is_some_and(|port| port.is_closed())
    }

    /// Counts what the port has not sent, and lets go of it.
    pub(super) fn detach_port(&mut self) {
        self.earlier_losses = self.losses();
        self.port = None;
    }

    /// Sends what ends every note. Returns whether some of it waits.
    pub(super) fn end_all_notes(&mut self) -> bool {
        // What is refused waits, as the record says.
        let _ = self.send_note_ends(Ends::All, Instant::now());
        self.are_note_ends_waiting()
    }

    pub(super) fn start_give_up_timer(&mut self, now: Instant) {
        self.note_end_retry.start_give_up_timer(now);
    }

    /// Whether a closed route has sent every end, or has offered them for long enough.
    pub(super) fn has_nothing_left_to_offer(&self, now: Instant) -> bool {
        !self.are_note_ends_waiting() || self.note_end_retry.is_finished(now, true)
    }

    pub(super) fn next_note_end_retry(&self) -> Option<Instant> {
        self.note_end_retry.next_due_at()
    }

    /// Sends what ends every note and lifts the pedals, not before anything that was sent. What
    /// the port does not take stays in the record, as pending.
    fn send_note_ends(&mut self, ends: Ends, at: Instant) -> Result<(), TrySendError<()>> {
        let count = match ends {
            Ends::All => self.sounding_notes.release_count(),
            Ends::Waiting => self.sounding_notes.pending(),
        };
        if count == 0 {
            self.note_end_retry.record_offer(at, false);
            return Ok(());
        }
        let Some(port) = self.port.clone() else {
            return self.keep_note_ends_pending();
        };
        let _mark = SendingGuard::new();
        let output = port.output.read();
        let Some(output) = output.as_ref() else {
            return self.keep_note_ends_pending();
        };
        let now = port.clock.to_instant(Instant::now());
        let end_time = self.latest_send_time.map_or(now, |latest| latest.max(now));
        let mut result = Ok(());
        let mut is_any_taken = false;
        let sent = output.with(|output| {
            let emit = |packet| {
                // After one that is refused, the rest waits too, so that the order stays.
                if result.is_ok() {
                    result = output
                        .send_at(end_time, &[in_protocol(packet, port.protocol)])
                        .map_err(error_without_packets);
                    is_any_taken |= result.is_ok();
                }
                result.is_ok()
            };
            match ends {
                Ends::All => self.sounding_notes.release(emit),
                Ends::Waiting => self.sounding_notes.release_pending(emit),
            }
        });
        // On another thread of a page: the ends wait for the page's next step.
        if sent.is_none() {
            self.sounding_notes.release(|_| false);
            self.note_end_retry.record_offer(at, true);
            return Err(TrySendError::Disconnected(()));
        }
        if is_any_taken {
            self.latest_send_time = Some(end_time);
            self.note_ends_time = Some(end_time);
        }
        let are_waiting = self.are_note_ends_waiting();
        self.note_end_retry.record_offer(at, are_waiting);
        result
    }

    /// Offers the ends that wait, before `packets` go, or an end of an old note could stop a new
    /// one. While they are refused, `packets` are too.
    pub(super) fn send_waiting_ends_first(
        &mut self,
        connections: &Connections,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        if !self.are_note_ends_waiting() {
            return Ok(());
        }
        let result = self.send_note_ends(Ends::Waiting, Instant::now());
        if result.is_err() {
            connections.wake();
        }
        result.map_err(|error| match error {
            TrySendError::Full(()) => TrySendError::Full(packets.to_vec()),
            TrySendError::Disconnected(()) => TrySendError::Disconnected(packets.to_vec()),
        })
    }

    /// Takes the offset of the packets that follow.
    fn set_latency_offset(&mut self, offset: Seconds) {
        if offset != self.latency_offset {
            self.latency_offset = offset;
            // Or what is sent from here on could pass what was sent with the other offset.
            self.offset_change_time = self.latest_send_time;
        }
    }

    /// Sends `packets` for `at`, a time of the client's clock, and keeps what they start.
    pub(super) fn send_packets(
        &mut self,
        connections: &Connections,
        at: tutti_ump::Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        let disconnected = || TrySendError::Disconnected(packets.to_vec());
        let port = self.port.clone().ok_or_else(disconnected)?;
        // A note that the record had no room for could not be ended.
        let room = self.sounding_notes.remaining_capacity();
        if packets
            .iter()
            .filter(|&&packet| starts_note(packet))
            .count()
            > room
        {
            return Err(TrySendError::Full(packets.to_vec()));
        }
        let earliest = self.note_ends_time.max(self.offset_change_time);
        let at = earliest.map_or(at, |earliest| at.max(earliest));
        let output = port.output.read();
        let output = output.as_ref().ok_or_else(disconnected)?;
        // On another thread of a page there is no port to reach.
        let sent = output.with(|output| {
            let sent = {
                let _mark = SendingGuard::new();
                output.send_at(at, packets)
            };
            match &sent {
                Ok(()) => {
                    // What the port does not take was left out, and starts and ends nothing.
                    for &packet in packets.iter().filter(|&&packet| output.takes(packet)) {
                        // It was taken, and there is room for it.
                        let _ = self.sounding_notes.send(packet, |_| true);
                    }
                    self.latest_send_time = self.latest_send_time.max(Some(at));
                }
                // The system need not have said that the port has ended.
                Err(TrySendError::Disconnected(_)) => connections.wake(),
                Err(TrySendError::Full(_)) => {}
            }
            sent
        });
        sent.unwrap_or_else(|| Err(disconnected()))
    }

    pub(super) fn give_up(&mut self, connections: &Connections, refused: &[Ump]) {
        let mut lost = 0;
        for (index, &packet) in refused.iter().enumerate() {
            let waiting = self.sounding_notes.pending();
            // The Note Off of a note that was refused with it ends no other note of the key.
            if !ends_a_note_among(&refused[..index], packet) {
                // Refused: what it would have ended waits, and nothing else changes.
                let _ = self.sounding_notes.send(packet, |_| false);
            }
            if self.sounding_notes.pending() == waiting {
                lost += 1;
            }
        }
        self.earlier_losses += Losses::lost(lost);
        if self.are_note_ends_waiting()
            && self.send_note_ends(Ends::Waiting, Instant::now()).is_err()
        {
            connections.wake();
        }
    }

    pub(super) fn release(&mut self, connections: &Connections) {
        if self.send_note_ends(Ends::All, Instant::now()).is_err() {
            connections.wake();
        }
    }

    /// Offers the ends that wait again, if it is time.
    pub(super) fn retry_note_ends(&mut self, now: Instant) {
        if self.note_end_retry.is_offer_due(now) {
            // What is refused is offered again.
            let _ = self.send_note_ends(Ends::Waiting, now);
        }
    }

    /// Keeps all the ends for the next port, as there is none to take them.
    fn keep_note_ends_pending(&mut self) -> Result<(), TrySendError<()>> {
        self.sounding_notes.release(|_| false);
        self.note_end_retry.pause_offers();
        Err(TrySendError::Disconnected(()))
    }

    /// Forgets the ends that wait, and counts them as lost.
    pub(super) fn count_given_up(&mut self) {
        let pending = self.sounding_notes.pending();
        if pending == 0 {
            return;
        }
        let losses = Losses::lost(pending as u64);
        match &self.live_route {
            Some(live_route) => live_route.open.lock().earlier_losses += losses,
            None => self.earlier_losses += losses,
        }
        self.sounding_notes = Record::new(MAX_SOUNDING_NOTES);
        self.note_end_retry.pause_offers();
    }

    fn are_note_ends_waiting(&self) -> bool {
        self.sounding_notes.pending() != 0
    }
}

/// Whether `packet` is the Note Off of a Note On among `before` that no Note Off among them is of.
fn ends_a_note_among(before: &[Ump], packet: Ump) -> bool {
    let decode = |packet: &Ump| packet.decode().ok();
    let Some(key) = decode(&packet).and_then(|message| message.ended_note()) else {
        return false;
    };
    let mut on = 0_usize;
    for message in before.iter().filter_map(decode) {
        if message.started_note() == Some(key) {
            on += 1;
        } else if message.ended_note() == Some(key) {
            on = on.saturating_sub(1);
        }
    }
    on > 0
}

/// Returns an end in the protocol that a port speaks: the record has it in that of the message that
/// started what it ends, and the port may have been opened again with the other one (M2-104
/// Appendix D.2 and D.3).
fn in_protocol(end: Ump, protocol: Option<Protocol>) -> Ump {
    let message = end.decode().ok();
    let translated = match protocol {
        Some(Protocol::Midi1) => message.and_then(|message| {
            let mut messages = message.to_midi1_messages(Translation::Default).ok()?;
            messages.next()
        }),
        Some(Protocol::Midi2) => message.and_then(|message| message.to_midi2().ok()),
        _ => None,
    };
    translated.map_or(end, Ump::from)
}

fn error_without_packets(error: TrySendError<Vec<Ump>>) -> TrySendError<()> {
    match error {
        TrySendError::Full(_) => TrySendError::Full(()),
        TrySendError::Disconnected(_) => TrySendError::Disconnected(()),
    }
}

/// Whether the packet starts a note, which the record then has to keep.
fn starts_note(packet: Ump) -> bool {
    let message = packet.decode();
    message.is_ok_and(|message| message.started_note().is_some())
}

impl SendRoute {
    pub(crate) fn new(config: OutputConfig) -> Self {
        Self::with_open_route(Arc::new(ConnectionCell::new(config)), OpenRoute::default())
    }

    fn with_open_route(cell: Arc<ConnectionCell<OutputConfig>>, open: OpenRoute) -> Self {
        Self {
            cell,
            open: Mutex::new(open),
        }
    }

    pub(crate) fn send_at(
        &self,
        connections: &Connections,
        at: Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        let disconnected = || TrySendError::Disconnected(packets.to_vec());
        let mut route = self.open.lock();
        if route.port.is_none() {
            return Err(disconnected());
        }
        // It asks for another port by now, or for this one to be opened again, so nothing more
        // goes to it as it is.
        if self.cell.is_asking_for_another_port() || self.cell.is_asking_to_reopen() {
            return Err(disconnected());
        }
        route.send_waiting_ends_first(connections, packets)?;
        let offset = self.cell.read_config(|config| config.latency_offset);
        route.set_latency_offset(offset);
        let at = connections.clock().to_instant(offset_time(at, offset));
        route.send_packets(connections, at, packets)
    }

    /// Ends what `refused` would have ended, as [`OutputConnection::give_up`] says.
    ///
    /// [`OutputConnection::give_up`]: crate::OutputConnection::give_up
    pub(crate) fn give_up(&self, connections: &Connections, refused: &[Ump]) {
        self.open.lock().give_up(connections, refused);
    }

    /// Ends what was sent. What the port refuses is offered again by the thread of `Ports`.
    pub(crate) fn release(&self, connections: &Connections) {
        self.open.lock().release(connections);
    }

    pub(crate) fn losses(&self) -> Losses {
        self.open.lock().losses()
    }
}

pub(crate) struct OutputPorts;

impl PortKind for OutputPorts {
    type Handle = Arc<OutputPort>;
    type Event = OutputEvent;
    type ConnectionState = Arc<SendRoute>;
    type Config = OutputConfig;

    fn table(connections: &Connections) -> &Mutex<PortsAndConnections<Self>> {
        &connections.outputs
    }

    fn has_direction(direction: PortDirection) -> bool {
        direction.is_output()
    }

    fn open_port(
        connections: &Connections,
        client: &Client,
        port: &Port,
    ) -> Result<Arc<OutputPort>, Error> {
        let output = client.open_output(port)?;
        let protocol = output.protocol();
        let destination = Destination::Port(output);
        let port = Arc::new(OutputPort::new(destination, protocol, connections.clock()));
        connections.open_output_ports.add(&port);
        Ok(port)
    }

    fn is_closed(port: &Arc<OutputPort>) -> bool {
        port.is_closed()
    }

    fn error(port: &Arc<OutputPort>) -> Option<Error> {
        let output = port.output.read();
        output.as_ref()?.with(Destination::error)?
    }

    fn protocol(port: &Arc<OutputPort>) -> Option<Protocol> {
        port.protocol
    }

    // Nothing arrives at an output.
    fn read(_: &Port, port: &Arc<OutputPort>, _: &mut [ConnectionEntry<Self>], _: Clock) -> Losses {
        port.unsent_losses()
    }

    fn attach(route: &mut Arc<SendRoute>, port: &Arc<OutputPort>, known_losses: Losses) {
        let mut target = route.open.lock();
        target.port = Some(Arc::clone(port));
        target.known_unsent = known_losses;
        // Before the app is told, so that they come before what it sends then.
        if target.are_note_ends_waiting() {
            // What is refused is offered again.
            let _ = target.send_note_ends(Ends::Waiting, Instant::now());
        }
    }

    fn end_notes_before_reopen(route: &mut Arc<SendRoute>) {
        // What is refused waits, and is offered to the port that is attached next.
        let _ = route.open.lock().send_note_ends(Ends::All, Instant::now());
    }

    fn detach(route: &mut Arc<SendRoute>, is_port_left_open: bool) {
        let mut target = route.open.lock();
        if let Some(port) = target.port.take() {
            let losses = port.unsent_losses().saturating_sub(target.known_unsent);
            target.earlier_losses += losses;
        }
        // The port is gone or starts anew, so it gets the ends when it is back.
        let _ = target.send_note_ends(Ends::All, Instant::now());
        // On a port that stays open, what is scheduled there still comes first.
        if !is_port_left_open {
            target.latest_send_time = None;
            target.note_ends_time = None;
            target.offset_change_time = None;
        }
    }

    fn give_up_note_ends(route: &mut Arc<SendRoute>) {
        let mut target = route.open.lock();
        // What is refused is counted below.
        let _ = target.send_note_ends(Ends::All, Instant::now());
        target.count_given_up();
    }

    fn give_up_after_drop(route: &mut Arc<SendRoute>) {
        route.open.lock().count_given_up();
    }

    const DIRECTION: PortDirection = PortDirection::Output;

    fn accepts_same_name(config: &OutputConfig) -> bool {
        config.accepts_same_name
    }

    fn chosen_port(config: &OutputConfig) -> Option<&SavedPort> {
        Some(&config.port)
    }

    fn leave_port(route: &mut Arc<SendRoute>) -> Option<Arc<SendRoute>> {
        let live_route = Arc::clone(route);
        let mut target = route.open.lock();
        // What is refused is offered again by the route that stays.
        let _ = target.send_note_ends(Ends::All, Instant::now());
        let port = target.port.take();
        if let Some(port) = &port {
            let losses = port.unsent_losses().saturating_sub(target.known_unsent);
            target.earlier_losses += losses;
        }
        let sounding_notes =
            std::mem::replace(&mut target.sounding_notes, Record::new(MAX_SOUNDING_NOTES));
        let mut old = OpenRoute {
            known_unsent: port
                .as_ref()
                .map_or(Losses::ZERO, |port| port.unsent_losses()),
            port,
            sounding_notes,
            latest_send_time: target.latest_send_time.take(),
            note_ends_time: target.note_ends_time.take(),
            latency_offset: target.latency_offset,
            offset_change_time: target.offset_change_time.take(),
            note_end_retry: std::mem::take(&mut target.note_end_retry),
            live_route: Some(live_route),
            earlier_losses: Losses::ZERO,
        };
        drop(target);
        if !old.are_note_ends_waiting() {
            return None;
        }
        // Without a port there is nobody to offer them to.
        if old.port.is_none() {
            old.count_given_up();
            return None;
        }
        old.note_end_retry.start_give_up_timer(Instant::now());
        let cell = Arc::new(ConnectionCell::new(route.cell.config()));
        Some(Arc::new(SendRoute::with_open_route(cell, old)))
    }

    fn end_notes_at_drop(route: &mut Arc<SendRoute>) -> bool {
        let mut target = route.open.lock();
        // What is refused is offered again, if the connection is kept for that.
        let _ = target.send_note_ends(Ends::All, Instant::now());
        let is_kept = target.port.is_some() && target.are_note_ends_waiting();
        if is_kept {
            target.note_end_retry.start_give_up_timer(Instant::now());
        }
        is_kept
    }

    fn retry_note_ends(route: &mut Arc<SendRoute>, now: Instant) {
        route.open.lock().retry_note_ends(now);
    }

    fn next_note_end_retry(route: &Arc<SendRoute>) -> Option<Instant> {
        route.open.lock().note_end_retry.next_due_at()
    }

    fn is_finished_after_drop(route: &Arc<SendRoute>, now: Instant) -> bool {
        let target = route.open.lock();
        let are_waiting = target.are_note_ends_waiting();
        target.note_end_retry.is_finished(now, are_waiting)
    }

    fn close(port: Arc<OutputPort>) -> Losses {
        // A virtual port is in no table.
        let Some(Destination::Port(output)) = port.take() else {
            return Losses::ZERO;
        };
        // One that has ended has nowhere to send what is left, and a drop does not wait for it.
        if output.is_closed() {
            drop(output);
            return Losses::ZERO;
        }
        match output.close() {
            Err(Error::TimedOut { unsent, .. }) => unsent,
            // There is no port left to report it on.
            Ok(()) | Err(_) => Losses::ZERO,
        }
    }

    fn discard(port: Arc<OutputPort>) {
        drop(port.take());
    }

    fn add_losses(route: &mut Arc<SendRoute>, losses: Losses) {
        route.open.lock().earlier_losses += losses;
    }

    fn opened_event(port: Port) -> OutputEvent {
        OutputEvent::Opened(port)
    }

    fn closed_event(port: Port, error: Option<Error>) -> OutputEvent {
        OutputEvent::Closed { port, error }
    }

    fn missing_event() -> OutputEvent {
        OutputEvent::Missing
    }

    fn not_opened_event(port: Port, error: Error) -> OutputEvent {
        OutputEvent::NotOpened { port, error }
    }

    fn ended_event(error: Error) -> OutputEvent {
        OutputEvent::Ended(error)
    }
}
