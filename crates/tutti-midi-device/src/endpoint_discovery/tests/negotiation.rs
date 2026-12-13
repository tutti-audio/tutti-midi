//! The steps of a discovery that is answered: Discovery, the Stream Configuration Request and the
//! Function Block discovery, against peers of each kind.

use super::*;

fn discovery_words() -> [u32; 4] {
    // M2-104 §7.1.1: version 1.1, every filter bit (e d n i s).
    [0xF000_0101, 0x0000_001F, 0, 0]
}

// M2-100 Table 4 steps 2 to 4 against a MIDI 2.0 device: Discovery, a Stream
// Configuration Request for MIDI 2.0 with JR both ways (§7.1.6.2: word 0
// `0x02 << 8 | RXJR << 1 | TXJR`), then a Function Block Discovery for all
// blocks, Info and Name (§7.1.7: block 0xFF, bits `n` and `i`).
/// Spec: m2-104/7.1.1#1
#[test]
fn the_happy_path_reaches_midi2_with_jr() {
    let t0 = Instant::now();
    let (mut c, first) = EndpointDiscovery::new(t0);
    let first = discovery_of(first);
    assert_eq!(first.0, discovery_words());
    assert_eq!(c.deadline(), Some(at(t0, 1000)));

    let mut peer = device();
    let (end, sent) = run(&mut c, &mut peer, first, at(t0, 10));
    assert_eq!(end, DiscoveryAction::Ended(DiscoveryEnding::Negotiated));
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[1].0, [0xF005_0203, 0, 0, 0]);
    assert_eq!(sent[2].0, [0xF010_FF03, 0, 0, 0]);
    assert_eq!(c.ending(), Some(DiscoveryEnding::Negotiated));
    assert_eq!(c.deadline(), None);

    // The peer now holds the configuration it was asked for, and the
    // discoverer has learned everything the peer declared, names included.
    assert_eq!(
        learned(&c).active(),
        StreamConfig {
            protocol: Field::Value(Protocol::Midi2),
            rx_jr: true,
            tx_jr: true
        }
    );
    assert_eq!(learned(&c).clone(), peer);
    assert_eq!(
        learned(&c).name().unwrap().as_str(),
        "A long endpoint name of 40 characters!"
    );
    assert_eq!(
        learned(&c).block(id(1)).unwrap().block_name().as_str(),
        "A function block name past thirteen bytes"
    );
    assert_eq!(
        learned(&c).block(id(1)).unwrap().ci_version(),
        Some(CiVersion::new(2).unwrap())
    );
}

// A peer that supports only MIDI 1.0 gets no Stream Configuration Request: what
// it reports already is what is wanted. Its one block has no name, and a conforming
// peer answers it with an empty one (§7.1.9), so the connection ends without the grace.
#[test]
fn a_midi1_peer_is_not_asked_to_change() {
    let t0 = Instant::now();
    let (mut c, first) = EndpointDiscovery::new(t0);
    let first = discovery_of(first);
    let mut peer = midi1_device(EndpointName::new("Keystep"));
    let (end, sent) = run(&mut c, &mut peer, first, t0);
    assert_eq!(end, DiscoveryAction::Ended(DiscoveryEnding::Negotiated));
    assert!(
        sent.iter().all(|p| (p.0[0] >> 16) & 0x3FF != 0x05),
        "no Stream Configuration Request"
    );
    assert_eq!(sent[1].0, [0xF010_FF03, 0, 0, 0]);
    assert_eq!(learned(&c).active().protocol, Field::Value(Protocol::Midi1));
    assert_eq!(learned(&c).name().unwrap().as_str(), "Keystep");
    assert_eq!(learned(&c).blocks().len(), 1);
}

// Each part the peer lacks is dropped from the request (§7.1.6.1 step 2 asks
// for the desired configuration; §7.1.2 says what is supported).
#[test]
fn the_request_asks_only_for_what_the_peer_supports() {
    let t0 = Instant::now();
    let (mut c, first) = EndpointDiscovery::new(t0);
    let first = discovery_of(first);
    let mut peer = Endpoint::builder(
        Capabilities::new(Protocols::Both).receiving_jr(true),
        Protocol::Midi1,
    )
    .build()
    .unwrap();
    let (_, sent) = run(&mut c, &mut peer, first, t0);
    assert_eq!(sent[1].0, [0xF005_0202, 0, 0, 0]);
    assert_eq!(learned(&c).active(), peer.active());
    // And the other direction.
    let (mut c, first) = EndpointDiscovery::new(t0);
    let first = discovery_of(first);
    let mut peer = Endpoint::builder(
        Capabilities::new(Protocols::Both).sending_jr(true),
        Protocol::Midi1,
    )
    .build()
    .unwrap();
    let (_, sent) = run(&mut c, &mut peer, first, t0);
    assert_eq!(sent[1].0, [0xF005_0201, 0, 0, 0]);
    assert_eq!(learned(&c).active(), peer.active());
}

#[test]
fn a_wanted_midi1_is_requested_of_a_midi2_peer() {
    let t0 = Instant::now();
    let wanted = StreamConfig {
        protocol: Field::Value(Protocol::Midi1),
        rx_jr: false,
        tx_jr: false,
    };
    let (mut c, first) = EndpointDiscovery::with_wanted(wanted, t0);
    let first = discovery_of(first);
    let mut peer = device();
    // The device starts in MIDI 1.0 without JR, which is what is wanted.
    let (_, sent) = run(&mut c, &mut peer, first, t0);
    assert!(sent.iter().all(|p| (p.0[0] >> 16) & 0x3FF != 0x05));
    // From MIDI 2.0 it is a request.
    let (mut c, first) = EndpointDiscovery::with_wanted(wanted, t0);
    let first = discovery_of(first);
    let mut peer = device();
    let _ = ask(
        &mut peer,
        Stream::StreamConfigurationRequest(StreamConfig {
            protocol: Field::Value(Protocol::Midi2),
            rx_jr: true,
            tx_jr: true,
        }),
    );
    let (_, sent) = run(&mut c, &mut peer, first, t0);
    assert_eq!(sent[1].0, [0xF005_0100, 0, 0, 0]);
    assert_eq!(learned(&c).active(), wanted);
}

// A peer already in the wanted configuration is not asked again: what the
// Notification of Discovery reports is kept.
#[test]
fn a_peer_already_configured_is_not_asked() {
    let t0 = Instant::now();
    let (mut c, first) = EndpointDiscovery::new(t0);
    let first = discovery_of(first);
    let mut peer = device();
    let configured = StreamConfig {
        protocol: Field::Value(Protocol::Midi2),
        rx_jr: true,
        tx_jr: true,
    };
    let _ = ask(&mut peer, Stream::StreamConfigurationRequest(configured));
    let (end, sent) = run(&mut c, &mut peer, first, t0);
    assert_eq!(end, DiscoveryAction::Ended(DiscoveryEnding::Negotiated));
    assert_eq!(sent.len(), 2);
    assert_eq!(learned(&c).active(), configured);
}

// §7.1.6.1 step 3: a receiver that cannot apply part of a request answers
// with the configuration it has. The connection reports what the Notification says, not what it asked for.
#[test]
fn a_notification_of_another_protocol_is_reported_as_it_is() {
    let t0 = Instant::now();
    let mut c = requested(t0);
    let a = c.on_message(notification(Protocol::Midi1, false, true), at(t0, 5));
    assert_eq!(a, DiscoveryAction::Ended(DiscoveryEnding::Negotiated));
    assert_eq!(
        learned(&c).active(),
        StreamConfig {
            protocol: Field::Value(Protocol::Midi1),
            rx_jr: false,
            tx_jr: true
        }
    );
}

#[test]
fn a_reserved_protocol_in_a_notification_is_midi1() {
    let t0 = Instant::now();
    let mut c = requested(t0);
    c.on_message(notification(Field::from_raw(9), true, true), t0);
    assert_eq!(learned(&c).active().protocol, Field::Value(Protocol::Midi1));
}

// Only a Notification answers the Request (§7.1.6.2: not before it arrives).
/// Spec: m2-104/7.1.6.2#1
#[test]
fn another_message_does_not_answer_the_request() {
    let t0 = Instant::now();
    let mut c = requested(t0);
    assert_eq!(
        c.on_message(stream(Stream::StartOfClip), t0),
        DiscoveryAction::Wait
    );
    assert_eq!(
        c.on_message(Message::Utility(tutti_ump::Utility::Noop), t0),
        DiscoveryAction::Wait
    );
    assert_eq!(c.ending(), None);
}
