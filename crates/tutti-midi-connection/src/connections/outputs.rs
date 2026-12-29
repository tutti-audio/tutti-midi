//! What is particular to outputs: sending, and closing without losing what was sent.
//!
//! Sending takes no lock that stays locked while a port is opened or closed, or while a function of
//! the app runs. A connection sends through its [`SendRoute`], which the thread of `Ports` points
//! at the open port.
//!
//! A route keeps a [`Record`] of what it has sent and not ended, and sends the ends itself: see
//! [`OpenRoute::send_note_ends`]. Its lock is taken after the lock of the outputs, never before.

use super::offset_time;
use super::outgoing::{Midi1Form, Outgoing, midi1_form};
use crate::page_local::PageLocal;
use std::borrow::Cow;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TrySendError;
use std::sync::{Arc, Weak};
use tutti_midi_os::tutti_units::Seconds;

use tutti_midi_os::tutti_midi_time::Clock;
use tutti_midi_os::tutti_ump;
use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::sender::Record;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_ump::translation::Translator;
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
    System(Output),
    /// Those who read a port that the program publishes.
    Published {
        sender: Sender,
        /// Set once the port is being removed.
        is_closing: Arc<AtomicBool>,
        /// What the port had not sent before it was opened.
        unsent_before: Losses,
    },
}

impl Destination {
    fn send_at(
        &self,
        at: tutti_ump::Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        match self {
            Self::System(output) => output.send_at(at, packets),
            Self::Published { sender, .. } => sender.send_at(at, packets),
        }
    }

    /// Whether it takes only the ends of notes any more.
    fn is_closing(&self) -> bool {
        match self {
            Self::System(_) => false,
            Self::Published { is_closing, .. } => is_closing.load(Ordering::Relaxed),
        }
    }

    fn takes(&self, packet: Ump) -> bool {
        match self {
            Self::System(output) => output.takes(packet),
            Self::Published { sender, .. } => sender.takes(packet),
        }
    }

    fn unsent(&self) -> Losses {
        match self {
            Self::System(output) => output.unsent(),
            Self::Published {
                sender,
                unsent_before,
                ..
            } => sender.unsent().saturating_sub(*unsent_before),
        }
    }

    fn is_closed(&self) -> bool {
        match self {
            Self::System(output) => output.is_closed(),
            Self::Published { sender, .. } => sender.is_closed(),
        }
    }

    fn error(&self) -> Option<Error> {
        match self {
            Self::System(output) => output.error(),
            Self::Published { sender, .. } => sender.error(),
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
    fn take(&self) -> Option<Destination> {
        self.output.write().take()?.into_inner()
    }

    /// Whether it is a published port that is being removed, and takes only the ends of notes.
    fn is_closing(&self) -> bool {
        let output = self.output.read();
        let is_closing = output
            .as_ref()
            .and_then(|output| output.with(Destination::is_closing));
        is_closing.unwrap_or(false)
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

struct OpenRoute {
    port: Option<Arc<OutputPort>>,
    /// What MIDI 1.0 sent to the port is read by, if the port speaks MIDI 2.0. It is of the port
    /// as it was attached.
    translator: Option<Box<Translator>>,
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
            translator: None,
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

    /// Keeps all the ends for the next port, as there is none to take them.
    fn keep_note_ends_pending(&mut self) -> Result<(), TrySendError<()>> {
        self.sounding_notes.release(|_| false);
        self.note_end_retry.pause_offers();
        Err(TrySendError::Disconnected(()))
    }

    /// Forgets the ends that wait, and counts them as lost.
    fn count_given_up(&mut self) {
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
    let translated = match protocol {
        Some(Protocol::Midi1) => match midi1_form(end) {
            Midi1Form::Messages(mut messages) => messages.next().map(Ump::from),
            Midi1Form::AsGiven | Midi1Form::Missing => None,
        },
        Some(Protocol::Midi2) => {
            let message = end.decode().ok();
            message
                .and_then(|message| message.to_midi2().ok())
                .map(Ump::from)
        }
        _ => None,
    };
    translated.unwrap_or(end)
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
        let full = || TrySendError::Full(packets.to_vec());
        let mut route = self.open.lock();
        let port = route.port.clone().ok_or_else(disconnected)?;
        // It asks for another port by now, or for this one to be opened again, or the port is
        // being removed, so nothing more goes to it as it is.
        if port.is_closing()
            || self.cell.is_asking_for_another_port()
            || self.cell.is_asking_to_reopen()
        {
            return Err(disconnected());
        }
        // Ends that wait go first, or an end of an old note could stop a new one.
        if route.are_note_ends_waiting() {
            let result = route.send_note_ends(Ends::Waiting, Instant::now());
            if result.is_err() {
                connections.wake();
            }
            result.map_err(|error| match error {
                TrySendError::Full(()) => full(),
                TrySendError::Disconnected(()) => disconnected(),
            })?;
        }
        let route = &mut *route;
        let outgoing = Outgoing::new(
            packets,
            port.protocol == Some(Protocol::Midi1),
            route.translator.as_deref_mut(),
        );
        let result = self.send_outgoing(connections, route, &port, at, &outgoing.packets);
        let translator = route.translator.as_deref_mut();
        match result {
            Ok(()) => {
                let left_out = outgoing.accept(translator);
                route.earlier_losses += Losses::refused(left_out);
                Ok(())
            }
            Err(error) => {
                // What comes back is what was given, not what it was translated to.
                let error = match (&outgoing.packets, error) {
                    (Cow::Borrowed(_), error) => error,
                    (Cow::Owned(_), TrySendError::Full(_)) => full(),
                    (Cow::Owned(_), TrySendError::Disconnected(_)) => disconnected(),
                };
                outgoing.undo(translator);
                Err(error)
            }
        }
    }

    /// Sends `packets`, which are in the version of MIDI that the port speaks, and keeps what they
    /// start and end. An error has these packets, not those of the call.
    fn send_outgoing(
        &self,
        connections: &Connections,
        route: &mut OpenRoute,
        port: &OutputPort,
        at: Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        let disconnected = || TrySendError::Disconnected(packets.to_vec());
        // A note that the record had no room for could not be ended.
        let room = route.sounding_notes.remaining_capacity();
        if packets
            .iter()
            .filter(|&&packet| starts_note(packet))
            .count()
            > room
        {
            return Err(TrySendError::Full(packets.to_vec()));
        }
        let offset = self.cell.read_config(|config| config.latency_offset);
        if offset != route.latency_offset {
            route.latency_offset = offset;
            // Or what is sent from here on could pass what was sent with the other offset.
            route.offset_change_time = route.latest_send_time;
        }
        let at = connections.clock().to_instant(offset_time(at, offset));
        let earliest = route.note_ends_time.max(route.offset_change_time);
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
                        let _ = route.sounding_notes.send(packet, |_| true);
                    }
                    route.latest_send_time = route.latest_send_time.max(Some(at));
                }
                // The system need not have said that the port has ended.
                Err(TrySendError::Disconnected(_)) => connections.wake(),
                Err(TrySendError::Full(_)) => {}
            }
            sent
        });
        sent.unwrap_or_else(|| Err(disconnected()))
    }

    /// Ends what `refused` would have ended, as [`OutputConnection::give_up`] says.
    ///
    /// [`OutputConnection::give_up`]: crate::OutputConnection::give_up
    pub(crate) fn give_up(&self, connections: &Connections, refused: &[Ump]) {
        let mut route = self.open.lock();
        let mut lost = 0;
        for (index, &packet) in refused.iter().enumerate() {
            let waiting = route.sounding_notes.pending();
            // The Note Off of a note that was refused with it ends no other note of the key.
            if !ends_a_note_among(&refused[..index], packet) {
                // Refused: what it would have ended waits, and nothing else changes.
                let _ = route.sounding_notes.send(packet, |_| false);
            }
            if route.sounding_notes.pending() == waiting {
                lost += 1;
            }
        }
        route.earlier_losses += Losses::lost(lost);
        if route.are_note_ends_waiting()
            && route.send_note_ends(Ends::Waiting, Instant::now()).is_err()
        {
            connections.wake();
        }
    }

    /// Ends what was sent. What the port refuses is offered again by the thread of `Ports`.
    pub(crate) fn release(&self, connections: &Connections) {
        let result = self.open.lock().send_note_ends(Ends::All, Instant::now());
        if result.is_err() {
            connections.wake();
        }
    }

    pub(crate) fn losses(&self) -> Losses {
        let open_route = self.open.lock();
        let mut losses = open_route.earlier_losses;
        if let Some(port) = &open_route.port {
            losses += port.unsent_losses().saturating_sub(open_route.known_unsent);
        }
        losses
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
        let (destination, protocol) = match connections.published.find_sender(port) {
            Some((sender, is_closing)) => {
                let unsent_before = sender.unsent();
                let destination = Destination::Published {
                    sender,
                    is_closing,
                    unsent_before,
                };
                (destination, port.protocol)
            }
            None => {
                let output = client.open_output(port)?;
                let protocol = output.protocol();
                (Destination::System(output), protocol)
            }
        };
        let port = Arc::new(OutputPort {
            output: RwLock::new(Some(PageLocal::new(destination))),
            last_unsent: Mutex::new(Losses::ZERO),
            protocol,
            clock: connections.clock(),
        });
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
        let mut open_route = route.open.lock();
        open_route.port = Some(Arc::clone(port));
        // With the MSB at once, no Data Entry is kept back that would need a timer to go out.
        open_route.translator = (port.protocol == Some(Protocol::Midi2))
            .then(|| Box::new(Translator::new().with_msb_at_once()));
        open_route.known_unsent = known_losses;
        // Before the app is told, so that they come before what it sends then.
        if open_route.are_note_ends_waiting() {
            // What is refused is offered again.
            let _ = open_route.send_note_ends(Ends::Waiting, Instant::now());
        }
    }

    fn end_sent_notes(route: &mut Arc<SendRoute>) {
        // What is refused waits, as the record says.
        let _ = route.open.lock().send_note_ends(Ends::All, Instant::now());
    }

    fn detach(route: &mut Arc<SendRoute>, is_port_left_open: bool) {
        let mut open_route = route.open.lock();
        if let Some(port) = open_route.port.take() {
            let losses = port.unsent_losses().saturating_sub(open_route.known_unsent);
            open_route.earlier_losses += losses;
        }
        open_route.translator = None;
        // The port is gone or starts anew, so it gets the ends when it is back.
        let _ = open_route.send_note_ends(Ends::All, Instant::now());
        // On a port that stays open, what is scheduled there still comes first.
        if !is_port_left_open {
            open_route.latest_send_time = None;
            open_route.note_ends_time = None;
            open_route.offset_change_time = None;
        }
    }

    fn give_up_note_ends(route: &mut Arc<SendRoute>) {
        let mut open_route = route.open.lock();
        // What is refused is counted below.
        let _ = open_route.send_note_ends(Ends::All, Instant::now());
        open_route.count_given_up();
    }

    fn has_waiting_note_ends(route: &Arc<SendRoute>) -> bool {
        route.open.lock().are_note_ends_waiting()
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
        let mut open_route = route.open.lock();
        // What is refused is offered again by the route that stays.
        let _ = open_route.send_note_ends(Ends::All, Instant::now());
        let port = open_route.port.take();
        open_route.translator = None;
        if let Some(port) = &port {
            let losses = port.unsent_losses().saturating_sub(open_route.known_unsent);
            open_route.earlier_losses += losses;
        }
        let sounding_notes = std::mem::replace(
            &mut open_route.sounding_notes,
            Record::new(MAX_SOUNDING_NOTES),
        );
        let mut old = OpenRoute {
            known_unsent: port
                .as_ref()
                .map_or(Losses::ZERO, |port| port.unsent_losses()),
            port,
            // It only sends ends.
            translator: None,
            sounding_notes,
            latest_send_time: open_route.latest_send_time.take(),
            note_ends_time: open_route.note_ends_time.take(),
            latency_offset: open_route.latency_offset,
            offset_change_time: open_route.offset_change_time.take(),
            note_end_retry: std::mem::take(&mut open_route.note_end_retry),
            live_route: Some(live_route),
            earlier_losses: Losses::ZERO,
        };
        drop(open_route);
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
        let mut open_route = route.open.lock();
        // What is refused is offered again, if the connection is kept for that.
        let _ = open_route.send_note_ends(Ends::All, Instant::now());
        let is_kept = open_route.port.is_some() && open_route.are_note_ends_waiting();
        if is_kept {
            open_route
                .note_end_retry
                .start_give_up_timer(Instant::now());
        }
        is_kept
    }

    fn retry_note_ends(route: &mut Arc<SendRoute>, now: Instant) {
        let mut open_route = route.open.lock();
        if open_route.note_end_retry.is_offer_due(now) {
            // What is refused is offered again.
            let _ = open_route.send_note_ends(Ends::Waiting, now);
        }
    }

    fn next_note_end_retry(route: &Arc<SendRoute>) -> Option<Instant> {
        route.open.lock().note_end_retry.next_due_at()
    }

    fn is_finished_after_drop(route: &Arc<SendRoute>, now: Instant) -> bool {
        let open_route = route.open.lock();
        let are_waiting = open_route.are_note_ends_waiting();
        open_route.note_end_retry.is_finished(now, are_waiting)
    }

    fn close(port: Arc<OutputPort>) -> Losses {
        // A published port is closed by the one that the app keeps.
        let Some(Destination::System(output)) = port.take() else {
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
