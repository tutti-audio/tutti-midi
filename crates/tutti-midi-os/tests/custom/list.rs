//! The list of ports and its events.

use tutti_midi_os::custom::Listing;
use tutti_midi_os::{Event, PortDirection, PortId};

use crate::loopback::{Rig, port};

/// The first listing queues `Present` for each port and then `Ready`, and `ports` is that list.
#[test]
fn the_first_listing_queues_present_for_each_port_then_ready() {
    let rig = Rig::open(vec![
        port(1, PortDirection::Input),
        port(2, PortDirection::Output),
    ]);
    let events = rig.events();
    assert_eq!(
        events,
        vec![
            Event::Present(port(1, PortDirection::Input)),
            Event::Present(port(2, PortDirection::Output)),
            Event::Ready,
        ]
    );
    assert_eq!(
        rig.client.ports(),
        vec![
            port(1, PortDirection::Input),
            port(2, PortDirection::Output)
        ]
    );
    assert_eq!(rig.client.losses().lost, 0);
}

/// `Ready` is queued once, with the first listing only.
#[test]
fn ready_comes_once() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    rig.events();
    rig.loopback().list(vec![
        port(1, PortDirection::Input),
        port(2, PortDirection::Input),
    ]);
    assert_eq!(
        rig.events(),
        vec![Event::Present(port(2, PortDirection::Input))]
    );
}

/// A listing that changes nothing queues nothing and does not call the hook; one that changes
/// something calls it once.
#[test]
fn a_listing_calls_the_hook_only_when_it_queued_an_event() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    rig.events();
    let before = rig.hook_calls();
    rig.loopback().list(vec![port(1, PortDirection::Input)]);
    assert!(rig.events().is_empty());
    assert_eq!(rig.hook_calls(), before);
    rig.loopback().list(Vec::new());
    assert_eq!(rig.hook_calls(), before + 1);
}

/// A port that is not in the listing is `Gone`, and one that changed is `Present` again.
#[test]
fn a_port_that_left_is_gone_and_one_that_changed_is_present() {
    let rig = Rig::open(vec![
        port(1, PortDirection::Input),
        port(2, PortDirection::Input),
    ]);
    rig.events();
    let mut renamed = port(2, PortDirection::Input);
    renamed.name = "Renamed".into();
    rig.loopback().list(vec![renamed.clone()]);
    assert_eq!(
        rig.events(),
        vec![Event::Gone(PortId::from(1)), Event::Present(renamed)]
    );
}

/// A handle the backend says has a new owner is `Gone` and then `Present`, though the port is
/// identical.
#[test]
fn a_replaced_port_is_gone_then_present() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    rig.events();
    let listing =
        Listing::new(vec![port(1, PortDirection::Input)]).with_replaced([PortId::from(1)]);
    rig.loopback().context.list(listing);
    assert_eq!(
        rig.events(),
        vec![
            Event::Gone(PortId::from(1)),
            Event::Present(port(1, PortDirection::Input)),
        ]
    );
}

/// A port whose identity changed under the same handle is `Gone` and then `Present`: a handle
/// never names another device.
#[test]
fn a_handle_never_names_another_identity() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    rig.events();
    let mut other = port(1, PortDirection::Input);
    other.identity = tutti_midi_os::OsPortIdentity::Other("another".into());
    rig.loopback().list(vec![other.clone()]);
    assert_eq!(
        rig.events(),
        vec![Event::Gone(PortId::from(1)), Event::Present(other)]
    );
}

/// Events past the capacity are counted lost, and the list is whole regardless.
#[test]
fn events_past_the_capacity_are_counted_lost() {
    let ports = (1..=5).map(|n| port(n, PortDirection::Input)).collect();
    let rig = Rig::with(ports, |builder| builder.event_capacity(2));
    assert_eq!(rig.client.ports().len(), 5);
    // Five `Present` and `Ready` made six events, and two are scheduled.
    assert_eq!(rig.client.losses().lost, 4);
    assert_eq!(rig.events().len(), 2);
}
