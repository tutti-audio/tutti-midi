//! What the service reports of an endpoint, as this crate's [`EndpointInfo`].

use tutti_midi_services::{self as binding, Endpoint};
use tutti_ump::discovery::Protocols;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::Protocol;

use crate::EndpointInfo;

/// The info the binding read of an endpoint, and its name where the service has one. The Group
/// Terminal Blocks and whether discovery completed are not carried: an endpoint whose discovery has not completed
/// is reported again when it does.
pub(super) fn endpoint_info_of(name: &str, binding_info: binding::EndpointInfo) -> EndpointInfo {
    EndpointInfo {
        name: Some(name.to_owned()).filter(|name| !name.is_empty()),
        version: Some(binding_info.info.version),
        has_static_function_blocks: binding_info.info.static_function_blocks,
        number_of_function_blocks: binding_info.info.number_of_function_blocks,
        protocols: binding_info.info.protocols,
        can_receive_jr_timestamps: binding_info.info.rx_jr,
        can_transmit_jr_timestamps: binding_info.info.tx_jr,
        protocol: binding_info.protocol.map(MaybeReserved::Value),
        identity: binding_info.identity,
        product_instance_id: binding_info.product_instance_id,
        blocks: binding_info.blocks,
    }
}

/// The protocols a port of `endpoint` supports, as the service reports them; `None` where its info
/// could not be read or names none.
pub(super) fn protocols_of(endpoint: &Endpoint) -> Option<Protocols> {
    endpoint
        .info
        .as_ref()
        .ok()
        .and_then(|info| info.info.protocols)
}

/// The protocol a port of `endpoint` is in, as the service reports it: the one agreed by MIDI 2.0
/// protocol negotiation, `None` until then (and where the info could not be read). The specification
/// gives no default, so none is made up.
pub(super) fn protocol_of(endpoint: &Endpoint) -> Option<Protocol> {
    endpoint.info.as_ref().ok().and_then(|info| info.protocol)
}

#[cfg(test)]
mod tests;
