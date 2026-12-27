//! What is particular to outputs: sending, and closing without losing what was sent.
//!
//! Sending takes no lock that stays locked while a port is opened or closed, or while a function of
//! the app runs. A connection sends through its [`SendRoute`], which the thread of `Ports` points
//! at the open port.

use std::cell::Cell;
use std::sync::mpsc::TrySendError;
use std::sync::{Arc, Weak};

use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_ump::{self, Ump};
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Client, Error, Output, Port, PortDirection};
use tutti_rt_lock::{Mutex, RwLock};
use web_time::Instant;

use super::Connections;
use super::ports_and_connections::{Connected, PortKind, PortsAndConnections};
use crate::output::OutputEvent;

thread_local! {
    static IS_SENDING: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread is in the middle of sending to a port.
pub(super) fn is_sending() -> bool {
    IS_SENDING.get()
}

/// Marks this thread as sending until it is dropped.
struct SendingMark {
    was_sending: bool,
}

impl SendingMark {
    fn new() -> Self {
        Self {
            was_sending: IS_SENDING.replace(true),
        }
    }
}

impl Drop for SendingMark {
    fn drop(&mut self) {
        IS_SENDING.set(self.was_sending);
    }
}

/// A port open for output, which senders and the thread of `Ports` share.
pub(crate) struct OutputPort {
    /// /// Empty once it is taken to be closed. Only that writes, so that senders do not wait for
    /// each other.
    output: RwLock<Option<Output>>,
    protocol: Option<Protocol>,
}

impl OutputPort {
    fn take(&self) -> Option<Output> {
        self.output.write().take()
    }

    /// Whether it has ended and has not been taken to be closed.
    fn is_closed(&self) -> bool {
        self.output.read().as_ref().is_some_and(Output::is_closed)
    }

    fn unsent(&self) -> Losses {
        let output = self.output.read();
        output.as_ref().map_or(Losses::ZERO, Output::unsent)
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
            output.is_some_and(|output| output.as_ref().is_some_and(Output::is_closed))
        })
    }
}

/// Where an output connection sends now.
#[derive(Default)]
pub(crate) struct SendRoute(Mutex<OpenRoute>);

#[derive(Default)]
struct OpenRoute {
    port: Option<Arc<OutputPort>>,
    /// What the port had not sent before the connection knew of it.
    known_unsent: Losses,
    /// What the ports before this one did not send.
    earlier_losses: Losses,
}

impl SendRoute {
    pub(crate) fn send_at(
        &self,
        connections: &Connections,
        at: Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        let disconnected = || TrySendError::Disconnected(packets.to_vec());
        let port = self.0.lock().port.clone().ok_or_else(disconnected)?;
        let since_start = at.saturating_duration_since(connections.clock_start());
        let micros = u64::try_from(since_start.as_micros()).unwrap_or(u64::MAX);
        let at = tutti_ump::Instant::from_micros(micros);
        let sent = {
            let _mark = SendingMark::new();
            let output = port.output.read();
            let output = output.as_ref().ok_or_else(disconnected)?;
            output.send_at(at, packets)
        };
        if matches!(sent, Err(TrySendError::Disconnected(_))) {
            // The system need not have said that the port has ended.
            connections.wake();
        }
        sent
    }

    pub(crate) fn losses(&self) -> Losses {
        let target = self.0.lock();
        let mut losses = target.earlier_losses;
        if let Some(port) = &target.port {
            losses += port.unsent().saturating_sub(target.known_unsent);
        }
        losses
    }
}

pub(crate) struct OutputPorts;

impl PortKind for OutputPorts {
    type Handle = Arc<OutputPort>;
    type Event = OutputEvent;
    type ConnectionState = Arc<SendRoute>;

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
        let port = Arc::new(OutputPort {
            output: RwLock::new(Some(output)),
            protocol,
        });
        connections.open_output_ports.add(&port);
        Ok(port)
    }

    fn is_closed(port: &Arc<OutputPort>) -> bool {
        port.is_closed()
    }

    fn error(port: &Arc<OutputPort>) -> Option<Error> {
        port.output.read().as_ref().and_then(Output::error)
    }

    fn protocol(port: &Arc<OutputPort>) -> Option<Protocol> {
        port.protocol
    }

    // Nothing arrives at an output.
    fn read(_: &Port, port: &Arc<OutputPort>, _: &mut [Connected<Self>], _: Instant) -> Losses {
        port.unsent()
    }

    fn attach(route: &mut Arc<SendRoute>, port: &Arc<OutputPort>, known_losses: Losses) {
        let mut target = route.0.lock();
        target.port = Some(Arc::clone(port));
        target.known_unsent = known_losses;
    }

    fn detach(route: &mut Arc<SendRoute>) {
        let mut target = route.0.lock();
        if let Some(port) = target.port.take() {
            let losses = port.unsent().saturating_sub(target.known_unsent);
            target.earlier_losses += losses;
        }
    }

    fn close(port: Arc<OutputPort>) -> Losses {
        let Some(output) = port.take() else {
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
        route.0.lock().earlier_losses += losses;
    }

    fn opened(port: Port) -> OutputEvent {
        OutputEvent::Opened(port)
    }

    fn closed(port: Port, error: Option<Error>) -> OutputEvent {
        OutputEvent::Closed { port, error }
    }

    fn refused(port: Port, error: Error) -> OutputEvent {
        OutputEvent::Refused { port, error }
    }

    fn ended(error: Error) -> OutputEvent {
        OutputEvent::Ended(error)
    }
}
