//! Walking the sequencer's clients and ports into the list of [`Port`]s.

use tutti_alsa::{Address, Client, ClientId, MidiVersion, PortCaps};
use tutti_ump::discovery::{EndpointReport, Protocols};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::Protocol;

use crate::{OsPortIdentity, Port, PortDirection, PortId};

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

/// The protocol a port takes: what the kernel delivers to it and takes from it.
///
/// Delivery goes by the client's `midi_version` and the port's MIDI 1.0 flag, never by the
/// client's UMP Endpoint record (`snd_seq_deliver_from_ump` and `snd_seq_deliver_to_ump` in the
/// kernel's `sound/core/seq/seq_ump_convert.c`, the same in 7.2.8 and in its main branch). So a
/// port that keeps MIDI 1.0, or whose client did not declare MIDI 2.0, is in MIDI 1.0; a legacy
/// client declares none. A client that declared MIDI 2.0 is given packets as they were sent, and
/// is in the protocol its record has in use, or in MIDI 2.0 if the record names none or a
/// reserved one.
pub(super) fn protocol_of(
    endpoint: Option<&EndpointReport>,
    client_version: Option<MidiVersion>,
    keeps_midi1: Option<bool>,
) -> Protocol {
    if keeps_midi1 == Some(true) || client_protocol(client_version) == Protocol::Midi1 {
        return Protocol::Midi1;
    }
    endpoint
        .and_then(|endpoint| endpoint.protocol)
        .and_then(MaybeReserved::value)
        .unwrap_or(Protocol::Midi2)
}

/// The protocols a client supports: its UMP Endpoint record's, else only the one it is in.
///
/// A record that lists none stays `None`: this is what the device says it supports, and the
/// version the kernel delivers in does not say what else it could.
pub(super) fn protocols_of(
    endpoint: Option<&EndpointReport>,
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
        let endpoint = seq.endpoint_info(client.id).ok()?;
        let protocols = protocols_of(endpoint.as_ref(), client.midi_version);
        for (port, direction) in listed {
            let protocol = protocol_of(endpoint.as_ref(), client.midi_version, port.keeps_midi1);
            ports.push(Port {
                id: port_id(port.address),
                identity: OsPortIdentity::alsa(client.name.as_str(), port.name.as_str()),
                name: display_name(&client.name, &port.name),
                direction,
                protocols,
                protocol: Some(protocol),
                endpoint: endpoint.clone(),
            });
        }
    }
    Some(ports)
}

#[cfg(test)]
mod tests;
