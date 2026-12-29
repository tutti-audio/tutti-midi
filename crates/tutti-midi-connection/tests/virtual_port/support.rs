//! What the cases share: packets, the endpoint that they publish, and connections that are open.

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::SavedPort;
use tutti_midi_connection::tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
use tutti_midi_connection::tutti_midi_os::tutti_ump::discovery::{
    Capabilities, Endpoint, Protocols,
};
use tutti_midi_connection::tutti_midi_os::tutti_ump::midi1::device_inquiry::IdentityReply;
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::{EndpointName, Protocol};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{
    ConnectionState, InputConfig, InputConnection, InputEvent, OutputConfig, OutputConnection,
    OutputEvent, Ports, VirtualPort,
};

/// A bound that only guards a hang. It is longer than the 30 seconds that a MIDI system has to
/// start, so that a slow start is not taken for one.
pub(crate) const HANG_GUARD: Duration = Duration::from_secs(45);

fn packet(word: u32) -> Ump {
    Ump::masked([word, 0, 0, 0])
}

/// A MIDI 1.0 Note On of `key` on the first channel.
pub(crate) fn note_on(key: u32) -> Ump {
    packet(0x2090_0064 | key << 8)
}

/// The Note Off of `key` that ends a note: with the release velocity 64, as for one whose own is
/// not known.
pub(crate) fn note_off(key: u32) -> Ump {
    packet(0x2080_0040 | key << 8)
}

pub(crate) fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("the cases run on the main thread")
}

pub(crate) fn endpoint_speaking(name: &str, protocol: Protocol) -> Endpoint {
    Endpoint::builder(Capabilities::new(Protocols::Both), protocol)
        .identity(IdentityReply::MIDI2_NON_COMMERCIAL)
        .name(EndpointName::new(name).expect("a name"))
        .build()
        .expect("an Endpoint")
}

/// Publishes a MIDI 1.0 port named `name`.
pub(crate) fn publish(ports: &Ports, name: &str) -> VirtualPort {
    ports
        .publish(main_thread(), &endpoint_speaking(name, Protocol::Midi1))
        .expect("a port")
}

/// Waits until `is_done`.
pub(crate) fn wait_until(what: &str, mut is_done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_done() {
        assert!(start.elapsed() < HANG_GUARD, "{what}: it does not happen");
        std::thread::yield_now();
    }
}

/// An input connection with what it is told.
pub(crate) struct InputWithEvents {
    pub(crate) connection: InputConnection,
    pub(crate) events: Receiver<InputEvent>,
}

impl InputWithEvents {
    pub(crate) fn connect(ports: &Ports, config: InputConfig) -> Self {
        let (sender, events) = mpsc::channel();
        let connection = ports.connect_input(config, move |event| {
            // The case may be over.
            let _ = sender.send(event);
        });
        Self { connection, events }
    }

    /// Connects to the port that `port` names, and waits until it is open.
    pub(crate) fn open(ports: &Ports, port: impl Into<SavedPort>) -> Self {
        let input = Self::connect(ports, InputConfig::port(port));
        input.expect_opened();
        input
    }

    pub(crate) fn next_event(&self) -> InputEvent {
        self.events.recv_timeout(HANG_GUARD).expect("an event")
    }

    pub(crate) fn expect_opened(&self) {
        loop {
            match self.next_event() {
                InputEvent::Opened(_) => return,
                InputEvent::Missing => {}
                event => panic!("{event:?}"),
            }
        }
    }

    pub(crate) fn next_packet(&self) -> Ump {
        match self.next_event() {
            InputEvent::Received { packet, .. } => packet,
            event => panic!("{event:?}"),
        }
    }

    /// Waits for the `Closed` of the port, and returns its error.
    pub(crate) fn expect_closed(&self) -> Option<tutti_midi_connection::tutti_midi_os::Error> {
        loop {
            match self.next_event() {
                InputEvent::Closed { error, .. } => return error,
                InputEvent::Received { .. } => {}
                event => panic!("{event:?}"),
            }
        }
    }
}

/// Waits until what arrived at `port` with no input connected has been thrown away. The thread of
/// `ports` opens this output, and throws the arrivals away, before it opens an input that is
/// connected after this returns.
pub(crate) fn wait_until_thrown_away(ports: &Ports, port: &VirtualPort) {
    drop(OutputWithEvents::open(ports, port));
}

/// An output connection with what it is told.
pub(crate) struct OutputWithEvents {
    pub(crate) connection: OutputConnection,
    pub(crate) events: Receiver<OutputEvent>,
}

impl OutputWithEvents {
    pub(crate) fn connect(ports: &Ports, config: OutputConfig) -> Self {
        let (sender, events) = mpsc::channel();
        let connection = ports.connect_output(config, move |event| {
            let _ = sender.send(event);
        });
        Self { connection, events }
    }

    /// Connects to the port that `port` names, and waits until it is open.
    pub(crate) fn open(ports: &Ports, port: impl Into<SavedPort>) -> Self {
        let output = Self::connect(ports, OutputConfig::port(port));
        output.expect_opened();
        output
    }

    pub(crate) fn next_event(&self) -> OutputEvent {
        self.events.recv_timeout(HANG_GUARD).expect("an event")
    }

    pub(crate) fn expect_opened(&self) {
        loop {
            match self.next_event() {
                OutputEvent::Opened(_) => return,
                OutputEvent::Missing => {}
                event => panic!("{event:?}"),
            }
        }
    }

    pub(crate) fn expect_closed(&self) -> Option<tutti_midi_connection::tutti_midi_os::Error> {
        match self.next_event() {
            OutputEvent::Closed { error, .. } => error,
            event => panic!("{event:?}"),
        }
    }

    pub(crate) fn send_now(&self, packets: &[Ump]) {
        self.connection
            .send_at(Instant::now(), packets)
            .expect("there is room");
    }

    /// Whether the connection waits for its port.
    pub(crate) fn is_waiting(&self) -> bool {
        matches!(self.connection.state(), ConnectionState::Lost(None))
    }
}
