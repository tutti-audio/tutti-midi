//! What the WinMM suites share: the peer, another application's ports, and the SysEx messages.

use std::sync::mpsc::{self, Receiver};
use tutti_midi_os::tutti_ump::midi1::U7;
use tutti_midi_os::tutti_ump::sysex7::{Packets, Payload};
use tutti_midi_os::tutti_ump::{Group, Ump};
use tutti_winmm::{Direction, Event, Input, Output, Port, ports};

use crate::support::{HANG_GUARD, Rig};

/// The port of direction `D` the driver reports as `name`: the loopback's own name for it.
pub(crate) fn port<D: Direction>(name: &str) -> Port<D> {
    ports::<D>()
        .into_iter()
        .find(|port| port.caps().name == name)
        .unwrap_or_else(|| panic!("winmm lists a port named {name}"))
}

/// Waits until winmm lists a port named `name` in both directions: the pair is there.
pub(crate) fn wait_listed(rig: &Rig, name: &str) {
    rig.until_true(|| {
        rig.client
            .ports()
            .iter()
            .filter(|port| port.name.contains(name))
            .count()
            >= 2
    });
}

/// An output of another application on the port named `name`.
pub(crate) fn peer_output(name: &str) -> Output {
    Output::open(&port::<Output>(name)).expect("the peer's output opens")
}

/// What another application's input on the port named `name` received, owned.
#[derive(Debug, PartialEq)]
pub(crate) enum Got {
    ChannelVoice(
        tutti_midi_os::tutti_ump::midi1::MidiChannel,
        tutti_midi_os::tutti_ump::midi1::channel_voice::Message,
    ),
    System(tutti_midi_os::tutti_ump::midi1::system::Message),
    Long(Vec<u8>),
    Other,
}

/// The peer's input on `name` and what it receives.
pub(crate) fn peer_input(name: &str) -> (Input, Received) {
    let (tx, rx) = mpsc::channel();
    let input = Input::open(&port::<Input>(name), move |event| {
        let got = match event {
            Event::ChannelVoice {
                channel, message, ..
            } => Got::ChannelVoice(channel, message),
            Event::System { message, .. } => Got::System(message),
            Event::Long { data, .. } => Got::Long(data.to_vec()),
            _ => Got::Other,
        };
        // The test may have ended: a send to a dropped receiver is the end.
        let _ = tx.send(got);
    })
    .expect("the peer's input opens");
    (input, Received(rx))
}

/// What the peer's input received.
pub(crate) struct Received(Receiver<Got>);

impl Received {
    /// The next event, waiting for it.
    pub(crate) fn next(&self) -> Got {
        self.0
            .recv_timeout(HANG_GUARD)
            .expect("the message arrives at the peer")
    }

    /// The bytes of a whole System Exclusive message, from its `0xF0` to its `0xF7`, however many
    /// buffers it came in.
    pub(crate) fn sysex(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        loop {
            match self.next() {
                Got::Long(part) => bytes.extend(part),
                other => panic!("the rest of a System Exclusive message, not {other:?}"),
            }
            if bytes.last() == Some(&0xF7) {
                return bytes;
            }
        }
    }
}

/// A payload of `len` 7-bit bytes, none of them the same as its neighbour.
pub(crate) fn payload(len: usize) -> Vec<u8> {
    (0..len)
        .map(|index| u8::try_from(index % 127).expect("seven bits") + 1)
        .collect()
}

/// The SysEx7 packets of `payload` on Group 1.
pub(crate) fn sysex_packets(payload: &[u8]) -> Vec<Ump> {
    Packets::from_payload(
        Group::MIN,
        Payload::try_from(payload).expect("seven-bit bytes"),
    )
    .collect()
}

/// The 7-bit values of `payload`, which the binding sends.
pub(crate) fn seven_bit(payload: &[u8]) -> Vec<U7> {
    payload
        .iter()
        .map(|byte| U7::new(*byte).expect("seven bits"))
        .collect()
}
