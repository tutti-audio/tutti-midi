//! The list the monitor keeps, and the events that report it.

use std::collections::BTreeSet;

use tutti_midi_os::Backend;
use tutti_midi_os::{Event, OsPortIdentity, PortDirection};

use super::support::endpoint_id;
use crate::support::{Pair, Rig, slot};

/// `Ready` comes once, after a `Present` for every port the list holds when it comes; a pair made
/// after it is `Present`, and the pair removed is `Gone` and no longer listed.
#[test]
fn ready_follows_the_ports_present_and_a_pair_comes_and_goes() {
    let _slot = slot();
    let rig = Rig::open(Backend::MidiServices, "list");
    let mut reported = BTreeSet::new();
    let at_ready = rig.wait_for_event(|event| match event {
        Event::Present(port) => {
            reported.insert(port.id);
            None
        }
        Event::Ready => Some(rig.client.ports()),
        _ => None,
    });
    let listed: BTreeSet<_> = at_ready.iter().map(|port| port.id).collect();
    assert_eq!(
        reported.intersection(&listed).count(),
        listed.len(),
        "every port listed at `Ready` was reported before it"
    );

    let pair = Pair::new("list");
    let port = rig.wait_for_event(|event| match event {
        Event::Present(port) if port.name == pair.first_name => Some(port),
        Event::Ready => panic!("`Ready` comes once"),
        _ => None,
    });
    assert!(matches!(&port.identity, OsPortIdentity::MidiServices(id) if !id.is_empty()));
    assert_eq!(port.direction, PortDirection::Bidirectional);
    assert_eq!(
        port.endpoint
            .as_ref()
            .and_then(|endpoint| endpoint.name.as_deref()),
        Some(pair.first_name.as_str()),
        "the service's name for the endpoint"
    );
    assert!(rig.client.ports().iter().any(|listed| listed.id == port.id));

    drop(pair);
    rig.wait_for_event(|event| match event {
        Event::Gone(handle) if handle == port.id => Some(()),
        Event::Ready => panic!("`Ready` comes once"),
        _ => None,
    });
    assert!(rig.client.ports().iter().all(|listed| listed.id != port.id));
}

/// A handle is for the endpoint: the id names it again whatever order the ports were reported in,
/// and two ends of a pair have two handles.
#[test]
fn an_endpoint_keeps_its_handle_and_the_ends_of_a_pair_have_two() {
    let _slot = slot();
    let rig = Rig::open(Backend::MidiServices, "handle");
    rig.ready();
    let pair = Pair::new("handle");
    let first = rig.port(&pair.first_name, |_| true);
    let second = rig.port(&pair.second_name, |_| true);
    assert_ne!(first.id, second.id);
    assert_ne!(endpoint_id(&first), endpoint_id(&second));
    let again = rig.port(&pair.first_name, |_| true);
    assert_eq!(again.id, first.id);
}

/// A handle that is not listed opens nothing, and a stale one never opens another device.
#[test]
fn a_handle_that_is_not_listed_is_not_found() {
    let _slot = slot();
    let rig = Rig::open(Backend::MidiServices, "stale");
    rig.ready();
    let handle = u64::MAX;
    assert!(matches!(
        rig.client.open_input(handle),
        Err(tutti_midi_os::Error::NotFound(found)) if u64::from(found) == handle
    ));
    assert!(matches!(
        rig.client.open_output(handle),
        Err(tutti_midi_os::Error::NotFound(_))
    ));
}

/// What the service reports of a loopback endpoint, which a peer writes MIDI 2.0 packets to
/// (`receive` and `send`): it supports both protocols, and none is agreed yet, so the port's protocol is none
/// (`Port::protocol` is `None` until the service reports one).
#[test]
fn a_loopback_endpoint_supports_both_protocols_and_has_agreed_none() {
    use tutti_midi_os::tutti_ump::discovery::Protocols;
    let _slot = slot();
    let rig = Rig::open(Backend::MidiServices, "protocols");
    rig.ready();
    let pair = Pair::new("protocols");
    let port = rig.wait_for_event(|event| match event {
        Event::Present(port) if port.name == pair.first_name => Some(port),
        _ => None,
    });
    assert_eq!(port.protocols, Some(Protocols::Both));
    let endpoint = port.endpoint.expect("the service reports the endpoint");
    assert_eq!(endpoint.protocols, Some(Protocols::Both));
    assert_eq!(endpoint.protocol, None);
    assert_eq!(
        port.protocol, None,
        "the specification gives no default before negotiation"
    );
}
