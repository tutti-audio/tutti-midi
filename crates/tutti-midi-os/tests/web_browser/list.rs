//! The granted access lists its ports, queues `Ready`, and says what the backend can do.

use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::{Backend, Event, OsPortIdentity};

use wasm_bindgen_test::wasm_bindgen_test;

use crate::support::*;

/// A browser that grants the access lists its ports, queues `Ready` after them, and leaves the
/// client open.
#[wasm_bindgen_test]
async fn a_granted_access_lists_its_ports_and_is_ready() {
    let _device = Device::take().await;
    let (client, _signal) = opened(true).await;
    assert!(client.error().is_none(), "{:?}", client.error());
    assert!(!client.is_closed());
    assert_eq!(client.backend(), Some(Backend::WebMidi));
    let mut present = 0;
    let mut ready = false;
    while let Some(event) = client.next_event() {
        match event {
            Event::Present(_) => {
                assert!(!ready, "a port is present before Ready");
                present += 1;
            }
            Event::Ready => ready = true,
            other => panic!("an event the first listing does not give: {other:?}"),
        }
    }
    assert!(ready);
    assert_eq!(present, client.ports().len());
}

/// What holds of every port Web MIDI lists: MIDI 1.0 in both facts, the browser's own id as the
/// identity, a name, and ids that are each its own.
#[wasm_bindgen_test]
async fn every_listed_port_is_midi1_under_its_web_midi_id() {
    let _device = Device::take().await;
    let (client, _signal) = opened(true).await;
    let ports = client.ports();
    assert!(
        !ports.is_empty(),
        "the system gives Chrome at least one port"
    );
    for port in &ports {
        assert_eq!(
            port.protocols,
            Some(tutti_midi_os::tutti_ump::discovery::Protocols::Midi1)
        );
        assert_eq!(port.protocol, Some(Protocol::Midi1));
        assert!(matches!(&port.identity, OsPortIdentity::WebMidi(id) if !id.is_empty()));
        assert!(!port.name.is_empty());
        assert!(port.endpoint.is_none());
    }
    let mut ids: Vec<_> = ports.iter().map(|port| port.id).collect();
    ids.sort_by_key(|id| u64::from(*id));
    ids.dedup();
    assert_eq!(ids.len(), ports.len(), "each port has an id of its own");
}

/// The capabilities say what the access was given: System Exclusive as asked, no endpoint to
/// publish, no MIDI 2.0.
#[wasm_bindgen_test]
async fn the_capabilities_are_what_the_access_was_given() {
    let _device = Device::take().await;
    let (with, _signal) = opened(true).await;
    let capabilities = with.capabilities();
    assert!(capabilities.has_sysex());
    assert!(
        !capabilities.has_virtual_endpoint()
            && !capabilities.has_midi2()
            && !capabilities.has_endpoint_info()
    );
    let (without, _signal) = opened(false).await;
    assert!(!without.capabilities().has_sysex());
}
