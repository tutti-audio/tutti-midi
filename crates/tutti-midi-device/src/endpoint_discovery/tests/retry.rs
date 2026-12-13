//! A peer that does not answer: the step is sent again, then the peer is read as MIDI 1.0.

use super::*;

// No reply at all: sent again at each STEP_TIMEOUT, three attempts in all, then a
// MIDI 1.0 device with its one inferred block. Time is passed as values.
#[test]
fn a_silent_peer_ends_as_midi1_after_the_retries() {
    let t0 = Instant::now();
    let (mut c, first) = EndpointDiscovery::new(t0);
    let first = discovery_of(first);
    assert_eq!(c.on_timeout(at(t0, 999)), DiscoveryAction::Wait);
    assert_eq!(c.on_timeout(at(t0, 1000)), DiscoveryAction::Send(first));
    assert_eq!(c.deadline(), Some(at(t0, 2000)));
    assert_eq!(c.on_timeout(at(t0, 1500)), DiscoveryAction::Wait);
    assert_eq!(c.on_timeout(at(t0, 2000)), DiscoveryAction::Send(first));
    assert_eq!(c.on_timeout(at(t0, 2999)), DiscoveryAction::Wait);
    assert_eq!(
        c.on_timeout(at(t0, 3000)),
        DiscoveryAction::Ended(DiscoveryEnding::Midi1Fallback)
    );
    assert_eq!(c.ending(), Some(DiscoveryEnding::Midi1Fallback));

    let e = learned(&c);
    assert_eq!(e.configuration().protocol, Field::Value(Protocol::Midi1));
    assert!(!e.configuration().rx_jr && !e.configuration().tx_jr);
    assert_eq!(
        e.capabilities(),
        discovery::Capabilities::new(discovery::Protocols::Midi1)
    );
    assert_eq!(e.blocks().len(), 1);
    assert_eq!(
        e.block(id(0)).unwrap().midi1(),
        Some(function_block::Midi1Bandwidth::Unrestricted)
    );
    assert_eq!(c.on_timeout(at(t0, 9000)), DiscoveryAction::Wait);
}

// A reply to a retry is as good as to the first send.
#[test]
fn a_retry_that_is_answered_goes_on() {
    let t0 = Instant::now();
    let (mut c, first) = EndpointDiscovery::new(t0);
    let first = discovery_of(first);
    let DiscoveryAction::Send(again) = c.on_timeout(at(t0, 1000)) else {
        panic!()
    };
    assert_eq!(again, first);
    let mut peer = device();
    let (end, _) = run(&mut c, &mut peer, again, at(t0, 1100));
    assert_eq!(end, DiscoveryAction::Ended(DiscoveryEnding::Negotiated));
}

// A peer that told us something but never its Stream Configuration is not one
// we know the protocol of: MIDI 1.0, keeping what it did say.
#[test]
fn a_peer_that_never_notifies_its_configuration_is_midi1() {
    let t0 = Instant::now();
    let (mut c, _) = EndpointDiscovery::new(t0);
    let mut peer = device();
    let replies = ask(&mut peer, discovery_asking(true, false));
    for r in replies {
        assert_eq!(c.on_message(msg(r), t0), DiscoveryAction::Wait);
    }
    c.on_timeout(at(t0, 1000));
    c.on_timeout(at(t0, 2000));
    assert_eq!(
        c.on_timeout(at(t0, 3000)),
        DiscoveryAction::Ended(DiscoveryEnding::Midi1Fallback)
    );
    assert_eq!(
        learned(&c).configuration().protocol,
        Field::Value(Protocol::Midi1)
    );
    assert_eq!(
        learned(&c).name().unwrap().as_str(),
        "A long endpoint name of 40 characters!"
    );
}

// A Request nobody answers is also a MIDI 1.0 device, though the peer's
// capabilities say MIDI 2.0.
#[test]
fn an_unanswered_request_falls_back_to_midi1() {
    let t0 = Instant::now();
    let mut c = requested(t0);
    assert_eq!(
        c.on_timeout(at(t0, 1000)),
        DiscoveryAction::Send(Ump::masked([0xF005_0203, 0, 0, 0]))
    );
    c.on_timeout(at(t0, 2000));
    assert_eq!(
        c.on_timeout(at(t0, 3000)),
        DiscoveryAction::Ended(DiscoveryEnding::Midi1Fallback)
    );
    assert_eq!(
        learned(&c).configuration().protocol,
        Field::Value(Protocol::Midi1)
    );
    assert!(
        learned(&c)
            .capabilities()
            .protocols()
            .contains(Protocol::Midi2)
    );
}
