//! `resolve`: a saved device against the devices present now.

use super::*;
use crate::identity::WinMmPort;

// Every case below is derived from the rule in `resolve`'s doc, not from a recorded run.

fn keys_info(table: &mut DeviceTable, n: u64) -> DeviceInfo {
    added(table.apply(OsChange::Present(keys(n))))
}

fn ordinals(candidates: &[DeviceInfo]) -> Vec<u32> {
    candidates.iter().map(|d| d.id.ordinal()).collect()
}

fn port(n: u64, unit: &str, name: &str, direction: PortDirection) -> OsDevice {
    OsDevice {
        handle: handle(n),
        identity: OsPortIdentity::Product(ProductInstanceId::new(unit).unwrap()),
        name: name.into(),
        direction,
    }
}

fn coremidi(n: u64, unique: i32, name: &str) -> OsDevice {
    OsDevice {
        handle: handle(n),
        identity: OsPortIdentity::CoreMidi(unique),
        name: name.into(),
        direction: PortDirection::Input,
    }
}

#[test]
fn a_lone_device_with_the_saved_name_is_only_the_same_name() {
    let mut table = DeviceTable::default();
    let info = keys_info(&mut table, 1);
    assert_eq!(table.resolve(&info), Some(Resolved::SameName(info)));
}

#[test]
fn a_saved_zero_with_two_alike_present_is_ambiguous() {
    let mut table = DeviceTable::default();
    let first = keys_info(&mut table, 1);
    keys_info(&mut table, 2);
    let Some(Resolved::Ambiguous(candidates)) = table.resolve(&first) else {
        panic!("two alike devices are ambiguous");
    };
    assert_eq!(ordinals(&candidates), [0, 1]);
}

#[test]
fn a_saved_ordinal_above_zero_is_ambiguous_even_with_one_device_present() {
    let mut table = DeviceTable::default();
    let first = keys_info(&mut table, 1);
    let second = keys_info(&mut table, 2);
    table.apply(OsChange::Gone(handle(2)));
    assert_eq!(second.id.ordinal(), 1);
    assert_eq!(
        table.resolve(&second),
        Some(Resolved::Ambiguous(vec![first])),
        "the lone #0 may be another unit than the saved #1"
    );
}

fn named(name: &str) -> WinMmPort {
    WinMmPort::Named {
        name: name.to_owned(),
        manufacturer: 1,
        product: 2,
    }
}

/// A saved WinMM identity with an interface path is the device itself: it
/// resolves exactly, where one with a name alone is only the same name.
#[test]
fn a_winmm_interface_path_resolves_exactly_and_a_name_only_by_name() {
    let mut table = DeviceTable::default();
    let on = |n, identity| OsDevice {
        handle: handle(n),
        identity,
        name: "USB MIDI".into(),
        direction: PortDirection::Input,
    };
    let path = OsPortIdentity::winmm_input(WinMmPort::Interface("\\\\?\\usb#vid_1".into()));
    let by_path = added(table.apply(OsChange::Present(on(1, path))));
    let by_name = added(table.apply(OsChange::Present(on(
        2,
        OsPortIdentity::winmm_input(named("Other")),
    ))));
    assert_eq!(
        table.resolve(&by_path),
        Some(Resolved::Exact(by_path.clone()))
    );
    assert_eq!(
        table.resolve(&by_name),
        Some(Resolved::SameName(by_name.clone()))
    );
}

/// A Windows MIDI Services endpoint is named by its device interface path, so a saved id
/// resolves exactly to the one endpoint that has it, of either direction.
#[test]
fn a_midi_services_endpoint_resolves_exactly_by_its_device_id() {
    let mut table = DeviceTable::default();
    let on = |n, id: &str, direction| OsDevice {
        handle: handle(n),
        identity: OsPortIdentity::MidiServices(id.into()),
        name: "Loopback".into(),
        direction,
    };
    let one = added(table.apply(OsChange::Present(on(
        1,
        "\\\\?\\swd#midisrv#a",
        PortDirection::Bidirectional,
    ))));
    let other = added(table.apply(OsChange::Present(on(
        2,
        "\\\\?\\swd#midisrv#b",
        PortDirection::Bidirectional,
    ))));
    assert_eq!(table.resolve(&one), Some(Resolved::Exact(one.clone())));
    assert_eq!(table.resolve(&other), Some(Resolved::Exact(other.clone())));
    assert_ne!(one.id, other.id);
}

/// A Web MIDI port is named by its `MIDIPort.id`, which the spec asks the browser to keep
/// across sessions, so a saved id resolves exactly to the port that has it.
#[test]
fn a_web_midi_port_resolves_exactly_by_its_port_id() {
    let mut table = DeviceTable::default();
    let on = |n, id: &str, direction| OsDevice {
        handle: handle(n),
        identity: OsPortIdentity::WebMidi(id.into()),
        name: "Keystep".into(),
        direction,
    };
    let input = added(table.apply(OsChange::Present(on(1, "in-a", PortDirection::Input))));
    let output = added(table.apply(OsChange::Present(on(2, "out-a", PortDirection::Output))));
    assert_eq!(table.resolve(&input), Some(Resolved::Exact(input.clone())));
    assert_eq!(
        table.resolve(&output),
        Some(Resolved::Exact(output.clone()))
    );
    assert_eq!(input.id.to_string(), "web-midi:in-a#0");
}

/// An input and an output of one WinMM unit share a name and driver ids, so
/// each is told by its direction: neither takes the other's ordinal.
#[test]
fn a_winmm_input_and_output_of_one_unit_are_both_ordinal_zero() {
    let mut table = DeviceTable::default();
    let on = |n, identity, direction| OsDevice {
        handle: handle(n),
        identity,
        name: "USB MIDI".into(),
        direction,
    };
    let input = added(table.apply(OsChange::Present(on(
        1,
        OsPortIdentity::winmm_input(named("USB MIDI")),
        PortDirection::Input,
    ))));
    let output = added(table.apply(OsChange::Present(on(
        2,
        OsPortIdentity::winmm_output(named("USB MIDI")),
        PortDirection::Output,
    ))));
    assert_eq!((input.id.ordinal(), output.id.ordinal()), (0, 0));
    assert_eq!(
        table.resolve(&input),
        Some(Resolved::SameName(input.clone()))
    );
    assert_eq!(
        table.resolve(&output),
        Some(Resolved::SameName(output.clone()))
    );
    assert_eq!(input.id.to_string(), "winmm-in:USB MIDI/0001:0002#0");
}

#[test]
fn nothing_alike_is_missing() {
    let mut table = DeviceTable::default();
    let info = DeviceInfo {
        id: DeviceId::new(OsPortIdentity::alsa("Keystep", "MIDI 1"), 0),
        name: "Keystep: MIDI 1".into(),
        direction: PortDirection::Input,
    };
    assert_eq!(table.resolve(&info), None);
    let listed = keys_info(&mut table, 1);
    table.apply(OsChange::Gone(handle(1)));
    assert_eq!(table.resolve(&listed), None);
}

/// `Keystep`/`MIDI 10` sorts right after `Keystep`/`MIDI 1`, and `Keysteo` just
/// before: only the devices with the saved identity are candidates.
#[test]
fn a_neighbouring_identity_is_not_a_candidate() {
    let mut table = DeviceTable::default();
    let first = keys_info(&mut table, 1);
    keys_info(&mut table, 2);
    table.apply(OsChange::Present(dev(
        3,
        "Keystep",
        "MIDI 10",
        PortDirection::Input,
    )));
    table.apply(OsChange::Present(dev(
        4,
        "Keysteo",
        "MIDI 1",
        PortDirection::Input,
    )));
    let Some(Resolved::Ambiguous(candidates)) = table.resolve(&first) else {
        panic!("two alike");
    };
    assert_eq!(ordinals(&candidates), [0, 1]);
    assert!(candidates.iter().all(|d| d.name == "Keystep: MIDI 1"));
}

/// A saved `#0` whose twin `#0` has left resolves to the survivor, now `#1`,
/// as a same-name match: the id cannot say it was once one of two.
#[test]
fn a_saved_zero_resolves_to_the_lone_survivor_of_a_pair_by_name_only() {
    let mut table = DeviceTable::default();
    let first = keys_info(&mut table, 1);
    let second = keys_info(&mut table, 2);
    table.apply(OsChange::Gone(handle(1)));
    assert_eq!(table.resolve(&first), Some(Resolved::SameName(second)));
}

/// One unit, three ports: a Product Instance Id is shared, the ordinals are
/// 0, 1, 2 by arrival, and the saved port is the one with its name and
/// direction, whatever its ordinal is now.
#[test]
fn a_unit_port_is_told_by_name_and_direction() {
    let mut table = DeviceTable::default();
    let in1 = added(table.apply(OsChange::Present(port(
        1,
        "u1",
        "Pad In",
        PortDirection::Input,
    ))));
    let out1 = added(table.apply(OsChange::Present(port(
        2,
        "u1",
        "Pad Out",
        PortDirection::Output,
    ))));
    let in2 = added(table.apply(OsChange::Present(port(
        3,
        "u1",
        "Pad Out",
        PortDirection::Input,
    ))));
    assert_eq!(
        [in1.id.ordinal(), out1.id.ordinal(), in2.id.ordinal()],
        [0, 1, 2]
    );
    assert_eq!(table.resolve(&in1), Some(Resolved::Exact(in1.clone())));
    assert_eq!(table.resolve(&out1), Some(Resolved::Exact(out1.clone())));
    assert_eq!(table.resolve(&in2), Some(Resolved::Exact(in2.clone())));

    // After a restart the ports arrive in another order: the saved ports are
    // still found by name and direction, not by ordinal.
    let mut after = DeviceTable::default();
    let pad_out_in = added(after.apply(OsChange::Present(port(
        9,
        "u1",
        "Pad Out",
        PortDirection::Input,
    ))));
    let pad_in = added(after.apply(OsChange::Present(port(
        8,
        "u1",
        "Pad In",
        PortDirection::Input,
    ))));
    assert_eq!(after.resolve(&in1), Some(Resolved::Exact(pad_in)));
    assert_eq!(after.resolve(&in2), Some(Resolved::Exact(pad_out_in)));
}

#[test]
fn a_unit_without_the_saved_port_is_ambiguous_over_its_ports() {
    let mut table = DeviceTable::default();
    let saved = added(table.apply(OsChange::Present(port(
        1,
        "u1",
        "Pad In",
        PortDirection::Input,
    ))));
    table.apply(OsChange::Gone(handle(1)));
    let other = added(table.apply(OsChange::Present(port(
        2,
        "u1",
        "Pad Out",
        PortDirection::Output,
    ))));
    assert_eq!(
        table.resolve(&saved),
        Some(Resolved::Ambiguous(vec![other]))
    );
}

/// A CoreMIDI unique id names one endpoint, so it is exact when present
/// whatever it is called now.
#[test]
fn a_coremidi_endpoint_is_exact_by_its_unique_id() {
    let mut table = DeviceTable::default();
    let saved = added(table.apply(OsChange::Present(coremidi(1, 7, "Keys"))));
    table.apply(OsChange::Gone(handle(1)));
    let back = added(table.apply(OsChange::Present(coremidi(5, 7, "Keys (renamed)"))));
    assert_eq!(table.resolve(&saved), Some(Resolved::Exact(back)));
}

#[test]
fn a_unit_with_two_identical_ports_is_ambiguous() {
    let mut table = DeviceTable::default();
    let a = added(table.apply(OsChange::Present(port(
        1,
        "u1",
        "Pad",
        PortDirection::Input,
    ))));
    let b = added(table.apply(OsChange::Present(port(
        2,
        "u1",
        "Pad",
        PortDirection::Input,
    ))));
    assert_eq!(table.resolve(&a), Some(Resolved::Ambiguous(vec![a, b])));
}

/// A saved input whose name now belongs to an output-only device would fail to
/// open, so it is not a same-name match. Bidirectional still serves either way.
#[test]
fn a_lone_device_that_no_longer_goes_the_saved_way_is_ambiguous() {
    let mut table = DeviceTable::default();
    let saved = keys_info(&mut table, 1);
    table.apply(OsChange::Present(dev(
        1,
        "Keystep",
        "MIDI 1",
        PortDirection::Output,
    )));
    let now = table.iter().next().cloned().unwrap();
    assert_eq!(table.resolve(&saved), Some(Resolved::Ambiguous(vec![now])));
}

#[test]
fn a_bidirectional_device_still_serves_a_saved_input() {
    let mut table = DeviceTable::default();
    let saved = keys_info(&mut table, 1);
    table.apply(OsChange::Present(dev(
        1,
        "Keystep",
        "MIDI 1",
        PortDirection::Bidirectional,
    )));
    let now = table.iter().next().cloned().unwrap();
    assert_eq!(table.resolve(&saved), Some(Resolved::SameName(now)));
}

/// **`bind` takes only what the policy trusts**: an exact device always; the
/// lone device of the saved name only under `OrSameName`; never an ambiguous
/// or missing resolution, whatever the policy.
#[test]
fn bind_takes_only_what_the_policy_trusts() {
    let mut table = DeviceTable::default();
    let alone = keys_info(&mut table, 1);
    let same_name = table.resolve(&alone).unwrap();
    assert_eq!(
        same_name.clone().bind(BindPolicy::ExactOnly),
        None,
        "a name is not an identity"
    );
    assert_eq!(same_name.bind(BindPolicy::OrSameName), Some(alone.clone()));

    let exact = Resolved::Exact(alone.clone());
    assert_eq!(
        exact.clone().bind(BindPolicy::ExactOnly),
        Some(alone.clone())
    );
    assert_eq!(exact.bind(BindPolicy::OrSameName), Some(alone.clone()));

    let several = Resolved::Ambiguous(vec![alone.clone(), alone.clone()]);
    for policy in [BindPolicy::ExactOnly, BindPolicy::OrSameName] {
        assert_eq!(several.clone().bind(policy), None, "{policy:?}");
    }
}

/// **`into_candidates` lists every device the saved one could be**, in the
/// order the resolution holds them: one for an exact or same-name match, the
/// several of an ambiguous one.
#[test]
fn into_candidates_lists_what_the_saved_device_could_be() {
    let mut table = DeviceTable::default();
    let first = keys_info(&mut table, 1);
    let second = keys_info(&mut table, 2);
    assert_eq!(
        Resolved::Exact(first.clone()).into_candidates(),
        vec![first.clone()]
    );
    assert_eq!(
        Resolved::SameName(second.clone()).into_candidates(),
        vec![second.clone()]
    );
    assert_eq!(
        Resolved::Ambiguous(vec![first.clone(), second.clone()]).into_candidates(),
        vec![first, second]
    );
}
