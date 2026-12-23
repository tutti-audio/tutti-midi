//! The ports an access lists, as this crate's list.

use js_sys::{Iterator, try_iter};
use tutti_ump::discovery::Protocols;
use tutti_ump::stream::Protocol;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{MidiAccess, MidiInput, MidiOutput, MidiPortDeviceState};

use super::names::display_name;
use crate::custom::Listing;
use crate::port_ids::PortIds;
use crate::{OsPortIdentity, Port, PortDirection};

/// The values of a `maplike` the browser gives, as objects of type `T`.
fn values<T: JsCast>(iterator: Iterator) -> Vec<T> {
    try_iter(&iterator)
        .ok()
        .flatten()
        .into_iter()
        .flatten()
        .filter_map(|value: Result<JsValue, JsValue>| value.ok())
        .filter_map(|value| value.dyn_into::<T>().ok())
        .collect()
}

/// A port as listed.
fn port(
    ids: &mut PortIds<(PortDirection, String)>,
    direction: PortDirection,
    id: String,
    name: Option<String>,
    manufacturer: Option<String>,
) -> Port {
    let shown = display_name(name.as_deref(), manufacturer.as_deref(), &id);
    Port::new(
        ids.id_for((direction, id.clone())),
        OsPortIdentity::WebMidi(id),
        shown,
        direction,
    )
    // Web MIDI carries MIDI 1.0 bytes and reports nothing else.
    .with_protocols(Protocols::Midi1)
    .with_protocol(Protocol::Midi1)
}

/// The connected ports of `access`: its inputs as input ports and its outputs as output ports.
pub(super) fn list_ports(
    access: &MidiAccess,
    ids: &mut PortIds<(PortDirection, String)>,
) -> Listing {
    let mut ports = Vec::new();
    for input in values::<MidiInput>(access.inputs().values()) {
        if input.state() == MidiPortDeviceState::Connected {
            ports.push(port(
                ids,
                PortDirection::Input,
                input.id(),
                input.name(),
                input.manufacturer(),
            ));
        }
    }
    for output in values::<MidiOutput>(access.outputs().values()) {
        if output.state() == MidiPortDeviceState::Connected {
            ports.push(port(
                ids,
                PortDirection::Output,
                output.id(),
                output.name(),
                output.manufacturer(),
            ));
        }
    }
    Listing::new(ports)
}
