//! What the thread's read of an input does at its cap. Needs the sequencer: run with
//! `--features sequencer-tests`.

use tutti_alsa::{Address, Client as Peer, PortCaps, PortId, PortType};
use tutti_ump::midi1::channel_voice::{Message as Voice, NoteNumber};
use tutti_ump::midi1::{MidiChannel, U7};
use tutti_ump::stream::Protocol;

use super::*;
use crate::time::Clock;
use crate::{Builder, OsPortIdentity, PortDirection, PortHandle};

/// A read that stops at its cap says the rest is still to be read, and the next read takes it
/// with no new event arriving, until a read finds the client empty.
#[test]
fn a_read_that_stops_at_its_cap_goes_on_at_the_next_turn() {
    let name = format!("tmo-{}-cap", std::process::id());
    let settings = Builder::new().name(&name).settings().expect("settings");
    let (platform, _thread) = crate::backend::open(&settings).expect("a platform");
    let core = Arc::new(Core::new(Clock::new(), settings, platform));
    let device_name = format!("{name}-device");
    let device = Peer::open_legacy(&device_name).expect("a peer");
    let out = device
        .open_port(
            "port",
            PortCaps::READ | PortCaps::SUBS_READ,
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .expect("a port");
    let port = Port {
        handle: PortHandle::from(u64::from(Address::new(
            device.id(),
            PortId::new(0).unwrap(),
        ))),
        identity: OsPortIdentity::alsa(device_name, "port"),
        name: "port".to_owned(),
        direction: PortDirection::Input,
        protocol: Protocol::Midi1,
        endpoint: None,
    };
    core.list(vec![port.clone()], |_| false);
    let state = Arc::new(InputState::new(
        port.handle,
        port.protocol,
        16,
        Arc::new(Status::default()),
    ));
    let handle = open_input(&core, &port, &state).expect("an input");
    let mut input = core
        .platform
        .take_pending()
        .pop()
        .expect("the input is handed to the thread");

    let note = Voice::note_on(NoteNumber::new(60).unwrap(), U7::new(100).unwrap());
    for _ in 0..5 {
        device
            .send_channel_voice(out, MidiChannel::MIN, &note)
            .expect("a send");
    }
    let mut taken = 0;
    let mut reads = 0;
    // No event arrives from here on: what is left is read because the cap said it was there.
    loop {
        input.read(&core, 2);
        reads += 1;
        while state.arrivals.pop().is_some() {
            taken += 1;
        }
        if !input.buffered {
            break;
        }
        assert!(reads < 10, "a read that stops at its cap goes on");
    }
    assert_eq!(taken, 5);
    // 2, 2, then 1: the last read finds the client empty before its cap.
    assert_eq!(reads, 3);
    drop(handle);
}

/// A read with room for everything does not stop at a cap.
#[test]
fn a_read_with_room_is_not_buffered() {
    let name = format!("tmo-{}-room", std::process::id());
    let settings = Builder::new().name(&name).settings().expect("settings");
    let (platform, _thread) = crate::backend::open(&settings).expect("a platform");
    let core = Arc::new(Core::new(Clock::new(), settings, platform));
    let device_name = format!("{name}-device");
    let device = Peer::open_legacy(&device_name).expect("a peer");
    device
        .open_port(
            "port",
            PortCaps::READ | PortCaps::SUBS_READ,
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .expect("a port");
    let port = Port {
        handle: PortHandle::from(u64::from(Address::new(
            device.id(),
            PortId::new(0).unwrap(),
        ))),
        identity: OsPortIdentity::alsa(device_name, "port"),
        name: "port".to_owned(),
        direction: PortDirection::Input,
        protocol: Protocol::Midi1,
        endpoint: None,
    };
    core.list(vec![port.clone()], |_| false);
    let state = Arc::new(InputState::new(
        port.handle,
        port.protocol,
        16,
        Arc::new(Status::default()),
    ));
    let _handle = open_input(&core, &port, &state).expect("an input");
    let mut input = core.platform.take_pending().pop().expect("an input");
    assert!(!input.read(&core, MAX_READ_EVENTS), "nothing to deliver");
    assert!(!input.buffered);
}
