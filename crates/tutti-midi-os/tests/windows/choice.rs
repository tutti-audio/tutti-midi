//! The choice between the two backends when both are compiled in.

use tutti_midi_os::Backend;
use tutti_midi_os::tutti_ump::discovery::Protocols;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::{Builder, OsPortIdentity, PortDirection};

use crate::support::{HANG_GUARD, LIST_INTERVAL, Pair, Rig, slot, unique};

/// With no choice made a client uses Windows MIDI Services: one port, reading and writing, for each
/// endpoint of a pair. With WinMM named it lists the MIDI 1.0 inputs and outputs of the same pair,
/// and a client opened one way does not see the other's ports.
#[test]
fn the_default_is_windows_midi_services_and_a_named_backend_is_used() {
    let _slot = slot();
    assert_eq!(
        Backend::available(),
        [Backend::MidiServices, Backend::WinMm]
    );
    let (wake, woken) = std::sync::mpsc::sync_channel(1);
    let default = Builder::new()
        .name(&unique("choice"))
        .notify(move || {
            let _ = wake.try_send(());
        })
        .open()
        .expect("a client opens with the default backend");
    assert_eq!(default.backend(), Some(Backend::MidiServices));
    let winmm = Rig::with(Backend::WinMm, "choicewm", |builder| {
        builder.list_interval(LIST_INTERVAL)
    });
    assert_eq!(winmm.client.backend(), Some(Backend::WinMm));
    let services = Rig::open(Backend::MidiServices, "choicesvc");
    let pair = Pair::new("choice");
    winmm.wait_until(|| {
        winmm
            .client
            .ports()
            .iter()
            .filter(|port| port.name.contains(&pair.first_name))
            .count()
            >= 2
    });
    services.port(&pair.first_name, |_| true);
    let named = |client: &tutti_midi_os::Client| -> Vec<_> {
        client
            .ports()
            .into_iter()
            .filter(|port| port.name.contains(&pair.first_name))
            .collect()
    };
    // The default client lists what the Windows MIDI Services client does.
    let listed = loop {
        let ports = named(&default);
        if !ports.is_empty() {
            break ports;
        }
        woken
            .recv_timeout(HANG_GUARD)
            .expect("the default client lists the pair");
    };
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].direction, PortDirection::Bidirectional);
    assert!(matches!(
        listed[0].identity,
        OsPortIdentity::MidiServices(_)
    ));
    assert_eq!(named(&services.client).len(), 1);

    let winmm_ports = named(&winmm.client);
    assert_eq!(winmm_ports.len(), 2);
    assert!(
        winmm_ports
            .iter()
            .all(|port| port.protocol == Some(Protocol::Midi1)
                && port.protocols == Some(Protocols::Midi1)
                && matches!(
                    port.identity,
                    OsPortIdentity::WinMmInput(_) | OsPortIdentity::WinMmOutput(_)
                ))
    );
    for direction in [PortDirection::Input, PortDirection::Output] {
        assert_eq!(
            winmm_ports
                .iter()
                .filter(|port| port.direction == direction)
                .count(),
            1,
            "one {direction:?}"
        );
    }
}

/// Each backend opens on its own, and closes without an error.
#[test]
fn each_backend_opens_on_its_own() {
    let _slot = slot();
    for api in [Backend::MidiServices, Backend::WinMm] {
        let client = Builder::new().backend(api).open().expect("a client");
        client.close();
        assert!(client.error().is_none());
    }
}

/// Each backend reports what it can do: Windows MIDI Services speaks MIDI 2.0 and reports its
/// endpoints' info, WinMM speaks MIDI 1.0 bytes with no Endpoint record, and neither publishes.
#[test]
fn each_backend_reports_its_capabilities() {
    let _slot = slot();
    let services = Rig::open(Backend::MidiServices, "capsvc");
    let capabilities = services.client.capabilities();
    assert!(
        capabilities.has_midi2() && capabilities.has_endpoint_info() && capabilities.has_sysex()
    );
    assert!(!capabilities.has_virtual_endpoint());
    let winmm = Rig::open(Backend::WinMm, "capwm");
    let capabilities = winmm.client.capabilities();
    assert!(capabilities.has_sysex());
    assert!(
        !capabilities.has_midi2()
            && !capabilities.has_endpoint_info()
            && !capabilities.has_virtual_endpoint()
    );
}
