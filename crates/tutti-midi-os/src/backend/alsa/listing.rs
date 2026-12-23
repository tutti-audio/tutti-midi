//! Walking the sequencer's clients and ports into the list of [`Port`]s.

use tutti_alsa::{Address, Client, ClientId, MidiVersion, PortCaps};
use tutti_ump::discovery::Protocols;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::Protocol;

use super::endpoint_info::from_record;
use crate::{EndpointInfo, OsPortIdentity, Port, PortDirection, PortId};

/// The id a port is listed under: its sequencer address.
pub(super) fn port_id(address: Address) -> PortId {
    PortId::from(u64::from(address))
}

/// The address an id names; `None` for an id no port here made.
pub(super) fn port_address(id: PortId) -> Option<Address> {
    Address::try_from(u64::from(id)).ok()
}

/// Which way a port with `caps` carries MIDI, if another client can subscribe to it either way.
/// A port that is readable but not subscribe-readable cannot be connected to, so listing it
/// would offer a port that fails to open.
pub(super) fn direction_of(caps: PortCaps) -> Option<PortDirection> {
    match (caps.can_read_from(), caps.can_write_to()) {
        (true, true) => Some(PortDirection::Bidirectional),
        (true, false) => Some(PortDirection::Input),
        (false, true) => Some(PortDirection::Output),
        (false, false) => None,
    }
}

/// The name shown for a port: `"Client: Port"`, as `aconnect -l` presents it, unless the port's
/// name already starts with the client's.
pub(super) fn display_name(client: &str, port: &str) -> String {
    if port.starts_with(client) {
        port.to_owned()
    } else {
        format!("{client}: {port}")
    }
}

/// The protocol a client is in, as the sequencer reports it: the one its UMP Endpoint record has in
/// use (`None` for a record that names none, or a reserved one), else the version the client gave,
/// which is what the kernel delivers to it and takes from it. A legacy client declares none and is
/// in MIDI 1.0, through the kernel's converter.
pub(super) fn protocol_of(
    endpoint: Option<&EndpointInfo>,
    client_version: Option<MidiVersion>,
) -> Option<Protocol> {
    match endpoint {
        Some(endpoint) => endpoint.protocol.and_then(MaybeReserved::value),
        None => Some(client_protocol(client_version)),
    }
}

/// The protocols a client supports: its UMP Endpoint record's, else only the one it is in.
pub(super) fn protocols_of(
    endpoint: Option<&EndpointInfo>,
    client_version: Option<MidiVersion>,
) -> Option<Protocols> {
    match endpoint {
        Some(endpoint) => endpoint.protocols,
        None => Some(client_protocol(client_version).into()),
    }
}

/// The protocol of a client of `client_version`, MIDI 1.0 for a legacy client.
fn client_protocol(client_version: Option<MidiVersion>) -> Protocol {
    client_version.map_or(Protocol::Midi1, Protocol::from)
}

/// The identity of the port at `address` as the sequencer has it now: its client's name and its
/// own. `None` if there is no such port.
pub(super) fn live_identity(client: &Client, address: Address) -> Option<OsPortIdentity> {
    let owner = client.client_info(address.client()).ok()??;
    let port = client.port_info(address).ok()??;
    Some(OsPortIdentity::alsa(owner.name, port.name))
}

/// Every port the sequencer lists that another client can subscribe to, read on `seq`. The
/// system client and the clients `is_own` names (this crate's, which would be offered back) are
/// skipped.
///
/// A client is asked about after its ports were read, not before: this crate marks a client as its
/// own before it makes the client's first port, so a client that has a port is already marked.
///
/// `None` when a query failed, so the list may be short: a short list reported as a look would
/// remove ports that are still there. `-ENOENT` is the end of a query and not a failure;
/// `-ENXIO` (a client that exits during the walk) is.
pub(super) fn list_ports(seq: &Client, is_own: impl Fn(ClientId) -> bool) -> Option<Vec<Port>> {
    let mut ports = Vec::new();
    for client in seq.clients().ok()? {
        let client = client.ok()?;
        if client.id == ClientId::SYSTEM {
            continue;
        }
        let mut listed = Vec::new();
        for port in seq.ports(client.id).ok()? {
            let port = port.ok()?;
            if let Some(direction) = direction_of(port.caps) {
                listed.push((port, direction));
            }
        }
        if listed.is_empty() || is_own(client.id) {
            continue;
        }
        let endpoint = seq.endpoint_info(client.id).ok()?.map(from_record);
        let (protocols, protocol) = (
            protocols_of(endpoint.as_ref(), client.midi_version),
            protocol_of(endpoint.as_ref(), client.midi_version),
        );
        for (port, direction) in listed {
            ports.push(Port {
                id: port_id(port.address),
                identity: OsPortIdentity::alsa(client.name.as_str(), port.name.as_str()),
                name: display_name(&client.name, &port.name),
                direction,
                protocols,
                protocol,
                endpoint: endpoint.clone(),
            });
        }
    }
    Some(ports)
}

#[cfg(test)]
mod tests;
