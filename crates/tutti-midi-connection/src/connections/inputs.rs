//! What is particular to inputs: what arrives, and what is lost of it.

use super::offset_time;
use crate::page_local::PageLocal;
use tutti_midi_os::tutti_midi_time::Clock;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::virtual_endpoint::Receiver;
use tutti_midi_os::{Arrival, Client, Error, Input, Port, PortDirection, SavedPort};
use tutti_rt_lock::Mutex;

use super::Connections;
use super::ports_and_connections::{ConnectionEntry, PortKind, PortsAndConnections, is_same};
use crate::input::{InputConfig, InputEvent};

pub(crate) struct InputPorts;

/// What an open input reads.
pub(crate) enum InputSource {
    /// A port of the system.
    System(Input),
    /// What other programs send to a port that the program publishes.
    Published {
        receiver: Receiver,
        protocol: Option<Protocol>,
        /// What the port had lost before it was opened.
        lost_before: Losses,
    },
}

impl InputSource {
    fn next_event(&self) -> Option<Arrival> {
        match self {
            Self::System(input) => input.next_event(),
            Self::Published { receiver, .. } => receiver.next_event(),
        }
    }

    fn losses(&self) -> Losses {
        match self {
            Self::System(input) => input.losses(),
            Self::Published {
                receiver,
                lost_before,
                ..
            } => receiver.losses().saturating_sub(*lost_before),
        }
    }

    fn is_closed(&self) -> bool {
        match self {
            Self::System(input) => input.is_closed(),
            Self::Published { receiver, .. } => receiver.is_closed(),
        }
    }

    fn error(&self) -> Option<Error> {
        match self {
            Self::System(input) => input.error(),
            Self::Published { receiver, .. } => receiver.error(),
        }
    }

    fn protocol(&self) -> Option<Protocol> {
        match self {
            Self::System(input) => input.protocol(),
            Self::Published { protocol, .. } => *protocol,
        }
    }
}

impl PortKind for InputPorts {
    type Handle = PageLocal<InputSource>;
    type Event = InputEvent;
    /// The packets lost, of which the connection has been told.
    type ConnectionState = Losses;
    type Config = InputConfig;

    fn losses(losses: &Losses) -> Losses {
        *losses
    }

    const DIRECTION: PortDirection = PortDirection::Input;

    fn accepts_same_name(config: &InputConfig) -> bool {
        config.accepts_same_name
    }

    fn chosen_port(config: &InputConfig) -> Option<&SavedPort> {
        config.port.as_ref()
    }

    fn table(connections: &Connections) -> &Mutex<PortsAndConnections<Self>> {
        &connections.inputs
    }

    fn has_direction(direction: PortDirection) -> bool {
        direction.is_input()
    }

    fn open_port(
        connections: &Connections,
        client: &Client,
        port: &Port,
    ) -> Result<PageLocal<InputSource>, Error> {
        let source = match connections.published.find_receiver(port) {
            Some(receiver) => InputSource::Published {
                lost_before: receiver.losses(),
                protocol: port.protocol,
                receiver,
            },
            None => InputSource::System(client.open_input(port)?),
        };
        Ok(PageLocal::new(source))
    }

    fn is_closed(input: &PageLocal<InputSource>) -> bool {
        input.with(InputSource::is_closed).unwrap_or(false)
    }

    fn error(input: &PageLocal<InputSource>) -> Option<Error> {
        input.with(InputSource::error)?
    }

    fn protocol(input: &PageLocal<InputSource>) -> Option<Protocol> {
        input.with(InputSource::protocol)?
    }

    fn read(
        port: &Port,
        input: &PageLocal<InputSource>,
        entries: &mut [ConnectionEntry<Self>],
        clock: Clock,
    ) -> Losses {
        // The ports are read on the thread that opened them.
        let losses = input.with(|input| {
            // What was lost by now came after what is in the queue. What is lost from now on is
            // told the next time, because more can be in the queue before it.
            let losses = input.losses();
            while let Some(arrival) = input.next_event() {
                for entry in entries.iter_mut().filter(|entry| entry.is_using(port)) {
                    entry.deliver(InputEvent::Received {
                        port: port.id,
                        packet: arrival.ump,
                        at: offset_time(
                            clock.to_reading(arrival.arrived_at),
                            -entry.cell.read_config(|config| config.latency_offset),
                        ),
                    });
                }
            }

            for entry in entries {
                if entry.is_using(port) {
                    entry.report_losses(port, losses);
                }
            }
            losses
        });
        losses.unwrap_or(Losses::ZERO)
    }

    // Which ports it uses is in its list of them, and that is all an input needs.
    fn attach(_: &mut Losses, _: &PageLocal<InputSource>, _: Losses) {}

    fn detach(_: &mut Losses, _: bool) {}

    fn close(input: PageLocal<InputSource>) -> Losses {
        drop(input);
        Losses::ZERO
    }

    fn discard(input: PageLocal<InputSource>) {
        drop(input);
    }

    // A closed input loses nothing more: what came before was read.
    fn add_losses(_: &mut Losses, _: Losses) {}

    fn opened_event(port: Port) -> InputEvent {
        InputEvent::Opened(port)
    }

    fn closed_event(port: Port, error: Option<Error>) -> InputEvent {
        InputEvent::Closed { port, error }
    }

    fn missing_event() -> InputEvent {
        InputEvent::Missing
    }

    fn not_opened_event(port: Port, error: Error) -> InputEvent {
        InputEvent::NotOpened { port, error }
    }

    fn ended_event(error: Error) -> InputEvent {
        InputEvent::Ended(error)
    }
}

impl ConnectionEntry<InputPorts> {
    /// Tells how much the port has lost in total, if it is more than before.
    fn report_losses(&mut self, port: &Port, total: Losses) {
        let mut open = self.open_ports.iter_mut();
        let Some(open) = open.find(|open| is_same(&open.port, port)) else {
            return;
        };
        let losses = total.saturating_sub(open.known_losses);
        open.known_losses = total;
        if losses != Losses::ZERO {
            self.state += losses;
            self.send(InputEvent::PacketsLost {
                port: port.id,
                losses,
            });
        }
    }
}
