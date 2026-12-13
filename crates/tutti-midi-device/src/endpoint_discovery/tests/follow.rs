//! A peer that goes on talking after a negotiated ending: what the discovery follows and what it ignores.

use super::*;

// A reply after the connection ended changes nothing.
#[test]
fn a_reply_after_settling_is_ignored() {
    let t0 = Instant::now();
    let (mut c, first) = EndpointDiscovery::new(t0);
    let first = discovery_of(first);
    c.on_timeout(at(t0, 1000));
    c.on_timeout(at(t0, 2000));
    c.on_timeout(at(t0, 3000));
    let before = learned(&c).clone();
    let mut peer = device();
    for r in answers(&mut peer, first) {
        assert_eq!(c.on_message(msg(r), at(t0, 3100)), DiscoveryAction::Wait);
    }
    assert_eq!(learned(&c).clone(), before);
    assert_eq!(c.ending(), Some(DiscoveryEnding::Midi1Fallback));
}

// §7.1.6.1 step 3: the Protocol and JR Timestamps in use are what the last
// Stream Configuration Notification says, so one after a negotiated ending is
// followed (and answered `Changed`); one that repeats what is held is not.
#[test]
fn a_notification_after_a_negotiated_ending_is_followed() {
    let t0 = Instant::now();
    let (mut c, first) = EndpointDiscovery::new(t0);
    let first = discovery_of(first);
    let mut peer = midi1_device(None);
    let (end, _) = run(&mut c, &mut peer, first, t0);
    assert_eq!(end, DiscoveryAction::Ended(DiscoveryEnding::Negotiated));
    assert_eq!(
        learned(&c).configuration().protocol,
        Field::Value(Protocol::Midi1)
    );
    assert_eq!(
        c.on_message(notification(Protocol::Midi2, true, false), t0),
        DiscoveryAction::Changed
    );
    let active = learned(&c).configuration();
    assert_eq!(active.protocol, Field::Value(Protocol::Midi2));
    assert!(active.rx_jr && !active.tx_jr);
    assert_eq!(
        c.on_message(notification(Protocol::Midi2, true, false), t0),
        DiscoveryAction::Wait
    );
}

/// A connection that has ended with `n` blocks, 0 to n-1, all named, and
/// declares its blocks `is_static`.
fn ended_with_blocks(t0: Instant, n: u8, is_static: bool) -> EndpointDiscovery {
    let mut c = in_blocks_declaring(t0, n, is_static);
    for i in 0..n {
        c.on_message(info_of(i), t0);
    }
    for i in 0..n {
        c.on_message(block_name_packet(i, Form::Complete, b"old"), t0);
    }
    assert_eq!(c.ending(), Some(DiscoveryEnding::Negotiated));
    c
}

fn info_moved(n: u8, first_group: u8) -> Message {
    let Message::Stream(Stream::FunctionBlockInfo(mut info)) = info_of(n) else {
        unreachable!()
    };
    info.first_group = MidiGroup::new(first_group).unwrap().into();
    stream(Stream::FunctionBlockInfo(info))
}

// §6.1.1: an Endpoint that declares its blocks static changes none of
// the properties of its Function Blocks after initial discovery: a Function
// Block Info or Name after the ending is not read.
#[test]
fn static_function_blocks_ignore_a_later_info_and_name() {
    let t0 = Instant::now();
    let mut c = ended_with_blocks(t0, 2, true);
    let before = learned(&c).clone();
    assert_eq!(
        c.on_message(info_moved(1, 9), at(t0, 50)),
        DiscoveryAction::Wait
    );
    assert_eq!(
        c.on_message(block_name_packet(1, Form::Complete, b"new"), at(t0, 50)),
        DiscoveryAction::Wait
    );
    assert_eq!(learned(&c).clone(), before);
}

// §7.1.8 and §7.1.9: an Endpoint that has not declared its blocks static sends
// a Notification when a property changes, and the connection follows it.
/// Spec: m2-104/6.1#2, m2-104/6.1#3, m2-104/6.1.1#4
#[test]
fn function_blocks_that_are_not_static_follow_a_later_info_and_name() {
    let t0 = Instant::now();
    let mut c = ended_with_blocks(t0, 2, false);
    assert_eq!(
        c.on_message(info_moved(1, 9), at(t0, 50)),
        DiscoveryAction::Changed
    );
    let moved = learned(&c).block(id(1)).unwrap();
    assert_eq!(moved.groups().first().get(), 9);
    // The Info carries no name: the one held stays.
    assert_eq!(moved.name().as_str(), "old");
    // The same Info again changes nothing.
    assert_eq!(
        c.on_message(info_moved(1, 9), at(t0, 60)),
        DiscoveryAction::Wait
    );
    assert_eq!(
        c.on_message(block_name_packet(1, Form::Complete, b"new"), at(t0, 70)),
        DiscoveryAction::Changed
    );
    assert_eq!(learned(&c).block(id(1)).unwrap().name().as_str(), "new");
    assert_eq!(learned(&c).block(id(0)).unwrap().groups().first().get(), 0);
}
