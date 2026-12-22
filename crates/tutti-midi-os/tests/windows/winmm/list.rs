//! The list the thread keeps from winmm's, and the events that report it.

use std::time::Duration;

use tutti_midi_os::Backend;
use tutti_midi_os::tutti_ump::discovery::Protocols;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::{Event, OsPortIdentity, PortDirection};

use super::support::wait_listed;
use crate::support::{Pair, Rig, slot};

/// A pair's ports are MIDI 1.0 inputs and outputs with no Endpoint, `Ready` comes once after the
/// ports present, and when the pair goes each port is `Gone`.
#[test]
fn a_pairs_ports_are_listed_as_midi1_and_gone_with_it() {
    let _slot = slot();
    let rig = Rig::open(Backend::WinMm, "list");
    rig.ready();
    let pair = Pair::new("list");
    wait_listed(&rig, &pair.first_name);
    let input = rig.port(&pair.first_name, |port| {
        port.direction == PortDirection::Input
    });
    let output = rig.port(&pair.first_name, |port| {
        port.direction == PortDirection::Output
    });
    assert_ne!(input.id, output.id);
    assert!(matches!(input.identity, OsPortIdentity::WinMmInput(_)));
    assert!(matches!(output.identity, OsPortIdentity::WinMmOutput(_)));
    for port in [&input, &output] {
        assert_eq!(port.protocol, Some(Protocol::Midi1));
        assert_eq!(port.protocols, Some(Protocols::Midi1));
        assert!(port.endpoint.is_none());
    }

    drop(pair);
    let mut gone = Vec::new();
    rig.wait_for_event(|event| match event {
        Event::Gone(handle) => {
            gone.push(handle);
            (gone.contains(&input.id) && gone.contains(&output.id)).then_some(())
        }
        Event::Ready => panic!("`Ready` comes once"),
        _ => None,
    });
    assert!(rig.client.ports().iter().all(|port| port.id != input.id));
}

/// A device that goes shifts winmm's list, and the ports behind it keep their handles.
#[test]
fn a_shifted_list_keeps_each_ports_handle() {
    let _slot = slot();
    let first = Pair::new("shift1");
    let second = Pair::new("shift2");
    let rig = Rig::open(Backend::WinMm, "shift");
    rig.ready();
    wait_listed(&rig, &first.first_name);
    wait_listed(&rig, &second.second_name);
    let handles = |rig: &Rig| -> Vec<_> {
        [&second.first_name, &second.second_name]
            .iter()
            .flat_map(|name| {
                [PortDirection::Input, PortDirection::Output]
                    .map(|direction| rig.port(name, |port| port.direction == direction).id)
            })
            .collect()
    };
    let before = handles(&rig);
    let gone_name = first.first_name.clone();
    drop(first);
    rig.wait_until(|| {
        rig.client
            .ports()
            .iter()
            .all(|port| !port.name.contains(&gone_name))
    });
    assert_eq!(handles(&rig), before);
}

/// An open on a list that has shifted since it was made looks again once and opens the port that
/// was meant: a client that lists only once in ten minutes still opens the right one.
#[test]
fn an_open_after_a_shift_looks_again_and_opens_what_was_meant() {
    let _slot = slot();
    let first = Pair::new("moved1");
    let second = Pair::new("moved2");
    // A client that lists often waits until winmm lists both pairs, so the one under test lists
    // them when it opens.
    let lister = Rig::open(Backend::WinMm, "lister");
    wait_listed(&lister, &first.second_name);
    wait_listed(&lister, &second.second_name);
    let rig = Rig::with(Backend::WinMm, "moved", |builder| {
        builder.list_interval(Duration::from_secs(600))
    });
    rig.ready();
    let (a, b) = (
        rig.port(&second.first_name, |port| {
            port.direction == PortDirection::Output
        }),
        rig.port(&second.second_name, |port| {
            port.direction == PortDirection::Input
        }),
    );
    // The first pair leaves: the second's ports are at other positions, and the client has not
    // listed since.
    drop(first);
    let input = rig
        .client
        .open_input(&b)
        .expect("an input on the port that was meant");
    let output = rig
        .client
        .open_output(&a)
        .expect("an output on the port that was meant");
    assert_eq!((input.port(), output.port()), (b.id, a.id));
}
