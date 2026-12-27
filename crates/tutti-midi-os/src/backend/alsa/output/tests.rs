//! What an output does with the packets its queue holds when it ends. Needs the sequencer: run
//! with `--features sequencer-tests`.

use std::time::Duration;

use tutti_alsa::{Client, MidiVersion, PortCaps, PortType};
use tutti_ump::discovery::Protocols;
use tutti_ump::midi1::channel_voice::{self, NoteNumber};
use tutti_ump::midi1::{MidiChannel, U7};
use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Message, Ump};

use super::*;
use crate::custom::OutputInterface;
use crate::output_state::OutputState;
use crate::test_support::Fixture;
use crate::{Builder, OsPortIdentity, PortDirection, PortId};

/// A client of this crate over a peer's port, and an output to it, opened as `Client::open_output`
/// does.
fn output_to_a_peer(
    tag: &str,
    close_timeout: Duration,
) -> (Fixture, Client, Arc<OutputState>, Output) {
    let name = format!("tmo-{}-{tag}", std::process::id());
    let fixture = Fixture::new(&Builder::new().name(&name).close_timeout(close_timeout));
    let (shared, _thread) = super::super::client::parts(&fixture.context).expect("a shared");
    let device = Client::open(&format!("{name}-device"), MidiVersion::Midi1).expect("a peer");
    device
        .open_port(
            "port",
            PortCaps::WRITE | PortCaps::SUBS_WRITE,
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .expect("a port");
    let address = tutti_alsa::Address::new(device.id(), tutti_alsa::PortId::new(0).unwrap());
    let port = Port {
        id: PortId::from(u64::from(address)),
        identity: OsPortIdentity::alsa(format!("{name}-device"), "port"),
        name: "port".to_owned(),
        direction: PortDirection::Output,
        protocols: Some(Protocols::Midi1),
        protocol: Some(Protocol::Midi1),
        endpoint: None,
    };
    fixture
        .context
        .list(crate::custom::Listing::new(vec![port.clone()]));
    let (sink, state) = fixture.output();
    let output = open_output(&shared, &fixture.context, &port, sink).expect("an output");
    (fixture, device, state, output)
}

/// A MIDI 1.0 Note On of key 60, velocity 100.
fn note() -> Ump {
    let note = NoteNumber::new(60).expect("a note number");
    let velocity = U7::new(100).expect("seven bits");
    let voice = channel_voice::Message::note_on(note, velocity);
    Ump::from(Message::midi1(MidiChannel::MIN, voice))
}

/// Dropping an output does not wait, and counts the packets its queue still had as lost: the
/// queue goes with the client.
#[test]
fn a_dropped_output_counts_what_it_still_holds() {
    let (fixture, _device, state, output) = output_to_a_peer("drop", Duration::from_secs(5));
    let an_hour = fixture.core.clock.now() + Duration::from_secs(3600);
    output
        .send_at(an_hour, &[note(), note(), note()])
        .expect("scheduled");
    assert_eq!(state.unsent(), Losses::ZERO);
    drop(output);
    assert_eq!(state.unsent(), Losses::lost(3));
}

/// A close that reaches its bound names the wait, and the packets it gave up on are counted.
#[test]
fn a_close_that_gives_up_counts_what_it_still_holds() {
    let (fixture, _device, state, output) = output_to_a_peer("giveup", Duration::from_millis(30));
    let an_hour = fixture.core.clock.now() + Duration::from_secs(3600);
    output
        .send_at(an_hour, &[note(), note()])
        .expect("scheduled");
    assert!(matches!(
        output.close(),
        Err(Error::TimedOut { unsent, .. }) if unsent == Losses::lost(2)
    ));
    // The framework's close lets go of the backend's half, which counts what the queue still had.
    drop(output);
    assert_eq!(state.unsent(), Losses::lost(2));
}

/// A close with nothing scheduled does not wait for anything.
#[test]
fn a_close_with_nothing_scheduled_is_at_once() {
    let (_fixture, _device, state, output) = output_to_a_peer("empty", Duration::from_millis(1));
    assert!(output.close().is_ok());
    drop(output);
    assert_eq!(state.unsent(), Losses::ZERO);
}

/// A port that went away since the listing is `NotFound`, though the kernel refuses the
/// subscription with a code it has for other refusals: here the client is there and its port is
/// not.
#[test]
fn an_output_to_a_port_that_went_away_is_not_found() {
    let name = format!("tmo-{}-gone-out", std::process::id());
    let fixture = Fixture::new(&Builder::new().name(&name));
    let (shared, _thread) = super::super::client::parts(&fixture.context).expect("a shared");
    let device = Client::open(&format!("{name}-device"), MidiVersion::Midi1).expect("a peer");
    let address = tutti_alsa::Address::new(device.id(), tutti_alsa::PortId::new(0).unwrap());
    let port = Port {
        id: PortId::from(u64::from(address)),
        identity: OsPortIdentity::alsa(format!("{name}-device"), "port"),
        name: "port".to_owned(),
        direction: PortDirection::Output,
        protocols: Some(Protocols::Midi1),
        protocol: Some(Protocol::Midi1),
        endpoint: None,
    };
    let (sink, _state) = fixture.output();
    let refused = open_output(&shared, &fixture.context, &port, sink).expect_err("no such port");
    assert!(
        matches!(refused, Error::NotFound(id) if id == port.id),
        "{refused:?}"
    );
}
