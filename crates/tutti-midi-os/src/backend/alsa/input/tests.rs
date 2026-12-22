//! What the thread's read of an input does at its cap. Needs the sequencer: run with
//! `--features sequencer-tests`.

use tutti_alsa::{Address, Client as Peer, PortCaps, PortType};
use tutti_ump::discovery::Protocols;
use tutti_ump::midi1::channel_voice::{Message as Voice, NoteNumber};
use tutti_ump::midi1::{MidiChannel, U7};
use tutti_ump::stream::Protocol;

use super::*;
use crate::custom::Listing;
use crate::test_support::Fixture;
use crate::{Builder, OsPortIdentity, PortDirection, PortId};

/// A read that stops at its cap says the rest is still to be read, and the next read takes it
/// with no new event arriving, until a read finds the client empty.
#[test]
fn a_read_that_stops_at_its_cap_goes_on_at_the_next_turn() {
    let name = format!("tmo-{}-cap", std::process::id());
    let fixture = Fixture::new(&Builder::new().name(&name).event_capacity(16));
    let (shared, _thread) = super::super::client::parts(&fixture.context).expect("a shared");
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
        id: PortId::from(u64::from(Address::new(
            device.id(),
            tutti_alsa::PortId::new(0).unwrap(),
        ))),
        identity: OsPortIdentity::alsa(device_name, "port"),
        name: "port".to_owned(),
        direction: PortDirection::Input,
        protocols: Some(Protocols::Midi1),
        protocol: Some(Protocol::Midi1),
        endpoint: None,
    };
    fixture.context.list(Listing::new(vec![port.clone()]));
    let (sink, state) = fixture.input();
    let handle = open_input(&shared, &fixture.context, &port, sink).expect("an input");
    let mut input = shared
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
        input.read(2);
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
    let fixture = Fixture::new(&Builder::new().name(&name).event_capacity(16));
    let (shared, _thread) = super::super::client::parts(&fixture.context).expect("a shared");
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
        id: PortId::from(u64::from(Address::new(
            device.id(),
            tutti_alsa::PortId::new(0).unwrap(),
        ))),
        identity: OsPortIdentity::alsa(device_name, "port"),
        name: "port".to_owned(),
        direction: PortDirection::Input,
        protocols: Some(Protocols::Midi1),
        protocol: Some(Protocol::Midi1),
        endpoint: None,
    };
    fixture.context.list(Listing::new(vec![port.clone()]));
    let (sink, _state) = fixture.input();
    let _handle = open_input(&shared, &fixture.context, &port, sink).expect("an input");
    let mut input = shared.take_pending().pop().expect("an input");
    assert!(!input.read(MAX_READ_EVENTS), "nothing to deliver");
    assert!(!input.buffered);
}

/// A port that went away since the listing is `NotFound`, as for an output.
#[test]
fn an_input_from_a_port_that_went_away_is_not_found() {
    let name = format!("tmo-{}-gone-in", std::process::id());
    let fixture = Fixture::new(&Builder::new().name(&name));
    let (shared, _thread) = super::super::client::parts(&fixture.context).expect("a shared");
    let device_name = format!("{name}-device");
    let device = Peer::open_legacy(&device_name).expect("a peer");
    let port = Port {
        id: PortId::from(u64::from(Address::new(
            device.id(),
            tutti_alsa::PortId::new(0).unwrap(),
        ))),
        identity: OsPortIdentity::alsa(device_name, "port"),
        name: "port".to_owned(),
        direction: PortDirection::Input,
        protocols: Some(Protocols::Midi1),
        protocol: Some(Protocol::Midi1),
        endpoint: None,
    };
    let (sink, _state) = fixture.input();
    let refused = open_input(&shared, &fixture.context, &port, sink).expect_err("no such port");
    assert!(
        matches!(refused, Error::NotFound(id) if id == port.id),
        "{refused:?}"
    );
}
