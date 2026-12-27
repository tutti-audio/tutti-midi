//! What is particular to inputs: what arrives, and what is lost of it.

use std::time::Duration;

use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Client, Error, Input, Port, PortDirection};
use tutti_rt_lock::Mutex;
use web_time::Instant;

use super::Connections;
use super::ports_and_connections::{Connected, PortKind, PortsAndConnections, is_same};
use crate::input::InputEvent;

pub(crate) struct InputPorts;

impl PortKind for InputPorts {
    type Handle = Input;
    type Event = InputEvent;
    /// The packets lost, of which the connection has been told.
    type KindRecord = Losses;

    fn table(connections: &Connections) -> &Mutex<PortsAndConnections<Self>> {
        &connections.inputs
    }

    fn has_direction(direction: PortDirection) -> bool {
        direction.is_input()
    }

    fn open_port(_: &Connections, client: &Client, port: &Port) -> Result<Input, Error> {
        client.open_input(port)
    }

    fn is_closed(input: &Input) -> bool {
        input.is_closed()
    }

    fn error(input: &Input) -> Option<Error> {
        input.error()
    }

    fn protocol(input: &Input) -> Option<Protocol> {
        input.protocol()
    }

    fn read(
        port: &Port,
        input: &Input,
        connected: &mut [Connected<Self>],
        start: Instant,
    ) -> Losses {
        // What was lost by now came after what is in the queue. What is lost from now on is told the
        // next time, because more can be in the queue before it.
        let losses = input.losses();
        while let Some(arrival) = input.next_event() {
            let age = Duration::from_micros(arrival.arrived_at.as_micros());
            for connected in connected
                .iter_mut()
                .filter(|connected| connected.is_using(port))
            {
                connected.send(InputEvent::Received {
                    port: port.id,
                    packet: arrival.ump,
                    at: start + age,
                });
            }
        }

        for connected in connected {
            if connected.is_using(port) {
                connected.report_losses(port, losses);
            }
        }
        losses
    }

    // Which ports it uses is in its list of them, and that is all an input needs.
    fn attach(_: &mut Losses, _: &Input, _: Losses) {}

    fn detach(_: &mut Losses) {}

    fn close(input: Input) -> Losses {
        drop(input);
        Losses::ZERO
    }

    fn discard(input: Input) {
        drop(input);
    }

    // A closed input loses nothing more: what came before was read.
    fn add_losses(_: &mut Losses, _: Losses) {}

    fn opened(port: Port) -> InputEvent {
        InputEvent::Opened(port)
    }

    fn closed(port: Port, error: Option<Error>) -> InputEvent {
        InputEvent::Closed { port, error }
    }

    fn refused(port: Port, error: Error) -> InputEvent {
        InputEvent::Refused { port, error }
    }

    fn ended(error: Error) -> InputEvent {
        InputEvent::Ended(error)
    }
}

impl Connected<InputPorts> {
    /// Tells how much the port has lost in total, if it is more than before.
    fn report_losses(&mut self, port: &Port, total: Losses) {
        let mut open = self.open.iter_mut();
        let Some(open) = open.find(|open| is_same(&open.port, port)) else {
            return;
        };
        let losses = total.saturating_sub(open.known_losses);
        open.known_losses = total;
        if losses != Losses::ZERO {
            self.kind_record += losses;
            self.send(InputEvent::Lost {
                port: port.id,
                losses,
            });
        }
    }
}
