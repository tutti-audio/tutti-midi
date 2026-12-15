use tutti_ump::discovery::Protocols;
use tutti_ump::stream::Protocol;

use super::*;
use crate::{OsPortIdentity, PortDirection};

fn port(handle: u64, name: &str) -> Port {
    Port {
        id: PortId::from(handle),
        identity: OsPortIdentity::alsa(name, "port"),
        name: name.to_owned(),
        direction: PortDirection::Input,
        protocols: Some(Protocols::Midi1),
        protocol: Some(Protocol::Midi1),
        endpoint: None,
    }
}

/// A short description of events: `+name` for Present, `-handle` for Gone, `ready`.
fn shape(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .map(|event| match event {
            Event::Ready => "ready".to_owned(),
            Event::Present(port) => format!("+{}", port.name),
            Event::Gone(handle) => format!("-{}", u64::from(*handle)),
        })
        .collect()
}

fn never(_: PortId) -> bool {
    false
}

/// The first listing is a Present per port, then Ready once.
#[test]
fn the_first_listing_is_a_present_per_port_then_ready() {
    let mut table = PortTable::new();
    assert!(matches!(
        table.port(PortId::from(1), PortDirection::Input),
        Err(Error::NotReady)
    ));
    let events = table.update(vec![port(2, "b"), port(1, "a")], never);
    assert_eq!(shape(&events), ["+a", "+b"]);
    assert!(matches!(table.finish_listing(), Some(Event::Ready)));
    assert!(table.finish_listing().is_none(), "Ready is reported once");
    assert!(table.port(PortId::from(1), PortDirection::Input).is_ok());
    assert_eq!(table.ports().len(), 2);
}

/// A repeat of the same list reports nothing.
#[test]
fn an_unchanged_repeat_reports_nothing() {
    let mut table = PortTable::new();
    table.update(vec![port(1, "a")], never);
    assert!(table.update(vec![port(1, "a")], never).is_empty());
}

/// A name, a protocol, a direction or an endpoint that changes is a Present with no Gone.
#[test]
fn a_changed_port_is_present_again_without_gone() {
    let mut table = PortTable::new();
    table.update(vec![port(1, "a")], never);
    table.finish_listing();
    let mut renamed = port(1, "a");
    renamed.name = "A renamed".to_owned();
    assert_eq!(shape(&table.update(vec![renamed], never)), ["+A renamed"]);
    let mut midi2 = port(1, "a");
    midi2.protocols = Some(Protocols::Midi2);
    midi2.protocol = Some(Protocol::Midi2);
    assert_eq!(shape(&table.update(vec![midi2.clone()], never)), ["+a"]);
    midi2.direction = PortDirection::Bidirectional;
    assert_eq!(shape(&table.update(vec![midi2.clone()], never)), ["+a"]);
    assert_eq!(
        table
            .port(PortId::from(1), PortDirection::Bidirectional)
            .ok(),
        Some(midi2)
    );
}

/// A port that is no longer listed is Gone, and is not kept.
#[test]
fn a_removed_port_is_gone() {
    let mut table = PortTable::new();
    table.update(vec![port(1, "a"), port(2, "b")], never);
    assert_eq!(shape(&table.update(vec![port(2, "b")], never)), ["-1"]);
    assert!(!table.has(PortId::from(1)));
    assert_eq!(table.ports().len(), 1);
}

/// A handle the operating system gives to another device is Gone, then Present.
#[test]
fn a_handle_under_another_identity_is_gone_then_present() {
    let mut table = PortTable::new();
    table.update(vec![port(1, "a")], never);
    assert_eq!(
        shape(&table.update(vec![port(1, "other")], never)),
        ["-1", "+other"]
    );
}

/// A port the operating system says has a new occupant is Gone, then Present, though the look
/// shows an identical one.
#[test]
fn a_departed_port_is_gone_then_present_though_identical() {
    let mut table = PortTable::new();
    table.update(vec![port(1, "a"), port(2, "b")], never);
    let events = table.update(vec![port(1, "a"), port(2, "b")], |handle| {
        handle == PortId::from(1)
    });
    assert_eq!(shape(&events), ["-1", "+a"]);
}

/// Gone events come before the Present events, so a reader that applies them in order never has
/// two devices under one handle.
#[test]
fn gone_comes_before_present() {
    let mut table = PortTable::new();
    table.update(vec![port(1, "a"), port(2, "b")], never);
    let events = table.update(vec![port(1, "other"), port(3, "c")], never);
    assert_eq!(shape(&events), ["-1", "-2", "+other", "+c"]);
}

/// The kept list is what the events say: replaying them over the old list gives the new one.
#[test]
fn the_events_replayed_over_the_old_list_give_the_new_list() {
    let mut table = PortTable::new();
    let mut replayed: BTreeMap<PortId, Port> = BTreeMap::new();
    for look in [
        vec![port(1, "a"), port(2, "b")],
        vec![port(2, "b"), port(3, "c")],
        vec![port(2, "renamed"), port(3, "other"), port(4, "d")],
        vec![],
    ] {
        for event in table.update(look, never) {
            match event {
                Event::Present(port) => {
                    replayed.insert(port.id, port);
                }
                Event::Gone(handle) => {
                    replayed.remove(&handle);
                }
                Event::Ready => {}
            }
        }
        let kept: BTreeMap<_, _> = table.ports().into_iter().map(|p| (p.id, p)).collect();
        assert_eq!(replayed, kept);
    }
}

/// A minted handle is never given to another key, not even after the first key is gone.
#[test]
fn minted_handles_are_never_reused() {
    let mut minter = PortIds::new();
    let a = minter.id("a");
    let b = minter.id("b");
    assert_ne!(a, b);
    assert_eq!(minter.id("a"), a, "a key keeps its handle");
    let c = minter.id("c");
    assert!(c != a && c != b);
}

/// A key that was never given a handle has none to look up, and a key that was keeps it though it
/// went away.
#[test]
fn a_handle_is_looked_up_without_minting() {
    let mut minter = PortIds::new();
    assert_eq!(minter.get(&"a"), None);
    let a = minter.id("a");
    assert_eq!(minter.get(&"a"), Some(a));
    assert_eq!(minter.get(&"b"), None, "looking up mints nothing");
    assert_ne!(minter.id("b"), a);
}

/// Two identical devices have two occurrences, so a device that goes keeps the others' keys.
#[test]
fn a_shifted_list_keeps_each_devices_handle() {
    let mut minter = PortIds::new();
    let mut key = |list: &[&'static str]| -> Vec<PortId> {
        with_occurrences(list)
            .into_iter()
            .map(|key| minter.id(key))
            .collect()
    };
    let before = key(&["synth", "pad", "pad"]);
    assert_eq!(
        with_occurrences(&["synth", "pad", "pad"]),
        [("synth", 0), ("pad", 0), ("pad", 1)]
    );
    // The synth, which was first in the list, goes: the others shift by one place.
    let after = key(&["pad", "pad"]);
    assert_eq!(after, before[1..]);
}

/// Opening is refused before the first listing is complete, for a handle that is not listed, and
/// for a direction the port does not allow; otherwise it names the port.
#[test]
fn a_port_opens_only_when_listed_ready_and_allowing_the_direction() {
    let mut table = PortTable::new();
    let handle = PortId::from(1);
    table.update(vec![port(1, "a")], never);
    assert!(
        matches!(
            table.port(handle, PortDirection::Input),
            Err(Error::NotReady)
        ),
        "the first listing is not complete"
    );
    table.finish_listing();
    assert_eq!(table.port(handle, PortDirection::Input).unwrap().name, "a");
    assert!(matches!(
        table.port(PortId::from(2), PortDirection::Input),
        Err(Error::NotFound(missing)) if missing == PortId::from(2)
    ));
    assert!(matches!(
        table.port(handle, PortDirection::Output),
        Err(Error::WrongDirection { id: wrong, needed: PortDirection::Output }) if wrong == handle
    ));
    let mut duplex = port(3, "b");
    duplex.direction = PortDirection::Bidirectional;
    table.update(vec![duplex], never);
    for direction in [PortDirection::Input, PortDirection::Output] {
        assert!(table.port(PortId::from(3), direction).is_ok());
    }
}
