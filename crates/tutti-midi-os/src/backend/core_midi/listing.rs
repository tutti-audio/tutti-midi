//! The ports: Core MIDI's sources and destinations, as this crate's list.

use tutti_core_midi::{Endpoint, EndpointKind, UniqueId};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{self, ProductInstanceId};

use super::thread::Shared;
use crate::custom::Listing;
use crate::{EndpointInfo, FunctionBlockInfo, OsPortIdentity, Port, PortDirection, PortId};

/// The id a port is listed under: its `MIDIUniqueID` as the unsigned number it is on the wire.
pub(super) fn port_id(unique: UniqueId) -> PortId {
    PortId::from(u64::from(unique.get().cast_unsigned()))
}

/// The `MIDIUniqueID` a port id names, if it is one.
pub(super) fn unique_id(id: PortId) -> Option<UniqueId> {
    u32::try_from(u64::from(id))
        .ok()
        .map(|raw| UniqueId::new(raw.cast_signed()))
}

/// The ports Core MIDI lists now: each source an input and each destination an output, never one
/// port of both. `shared` learns whether Core MIDI reports UMP Endpoints.
pub(super) fn look(shared: &Shared) -> Listing {
    // Not while an Endpoint of this process is being made: its ports are the process's own.
    let _publishing = super::process::PUBLISHING.lock();
    let infos = match tutti_core_midi::endpoints() {
        Ok(infos) => {
            shared
                .endpoint_info
                .store(true, std::sync::atomic::Ordering::Release);
            infos
        }
        Err(tutti_core_midi::Error::UmpEndpointUnsupported) => {
            shared
                .endpoint_info
                .store(false, std::sync::atomic::Ordering::Release);
            Vec::new()
        }
        // A failed read of the Endpoints is no Endpoint: the ports are listed without.
        Err(_) => Vec::new(),
    };
    let (sources, destinations) = (tutti_core_midi::sources(), tutti_core_midi::destinations());
    let listed: Vec<i32> = sources
        .iter()
        .map(|source| source.id().get())
        .chain(
            destinations
                .iter()
                .map(|destination| destination.id().get()),
        )
        .collect();
    let own = super::process::own_among(&listed);
    let mut ports = Vec::new();
    for source in sources {
        if own.contains(&source.id().get()) {
            continue;
        }
        let info = infos
            .iter()
            .find(|info| info.source_unique_id == Some(source.id()));
        ports.push(port(&source, PortDirection::Input, info));
    }
    for destination in destinations {
        if own.contains(&destination.id().get()) {
            continue;
        }
        let info = infos
            .iter()
            .find(|info| info.destination_unique_id == Some(destination.id()));
        ports.push(port(&destination, PortDirection::Output, info));
    }
    Listing::new(ports)
}

/// The port of `endpoint`: its name, its protocol as the endpoint reports it and the UMP Endpoint
/// Core MIDI has for it.
fn port<K: EndpointKind>(
    endpoint: &Endpoint<K>,
    direction: PortDirection,
    info: Option<&tutti_core_midi::EndpointInfo>,
) -> Port {
    let id = endpoint.id();
    let name = endpoint
        .display_name()
        .or_else(|| endpoint.name())
        .unwrap_or_else(|| format!("MIDI Endpoint {}", id.get()));
    let protocol = match endpoint.protocol() {
        Some(MaybeReserved::Value(protocol)) => Some(protocol),
        Some(MaybeReserved::Reserved(_)) => None,
        None => info.and_then(|info| match info.protocol {
            MaybeReserved::Value(protocol) => Some(protocol),
            MaybeReserved::Reserved(_) => None,
        }),
    };
    let mut port = Port::new(
        port_id(id),
        OsPortIdentity::CoreMidi(id.get()),
        &name,
        direction,
        info.and_then(|info| info.protocols),
        protocol,
    );
    port.endpoint = info.map(endpoint_info_of);
    port
}

/// The UMP Endpoint Core MIDI reports, as this crate's `EndpointInfo`.
///
/// Core MIDI does not report the UMP version of an Endpoint, and the field is not optional: it is the
/// version `tutti_ump` implements.
fn endpoint_info_of(info: &tutti_core_midi::EndpointInfo) -> EndpointInfo {
    EndpointInfo {
        name: info.name.clone(),
        info: stream::EndpointInfo {
            version: tutti_ump::discovery::Endpoint::VERSION,
            static_function_blocks: info.static_function_blocks,
            number_of_function_blocks: info.number_of_function_blocks,
            protocols: info.protocols,
            rx_jr: info.rx_jr,
            tx_jr: info.tx_jr,
        },
        protocol: Some(info.protocol),
        identity: info.identity,
        product_instance_id: info
            .instance
            .as_deref()
            .and_then(|text| ProductInstanceId::new(text).ok()),
        blocks: info
            .blocks
            .iter()
            .map(|block| FunctionBlockInfo {
                info: block.info,
                name: block.name.clone(),
            })
            .collect(),
    }
}
