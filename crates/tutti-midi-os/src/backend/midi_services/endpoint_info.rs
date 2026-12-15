//! What the service declares of an endpoint, as this crate's [`EndpointInfo`].

use tutti_midi_services::{Endpoint, EndpointInfo as Declared};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::Protocol;

use crate::{EndpointInfo, FunctionBlockInfo};

/// The endpoint's declared info, and its name where the service has one. The Group Terminal Blocks
/// and whether discovery completed are not carried: an endpoint whose discovery has not completed
/// is reported again when it does.
pub(super) fn from_declared(name: &str, declared: Declared) -> EndpointInfo {
    EndpointInfo {
        name: Some(name.to_owned()).filter(|name| !name.is_empty()),
        info: declared.info,
        protocol: declared.protocol.map(MaybeReserved::Value),
        identity: declared.identity,
        product_instance_id: declared.product_instance_id,
        blocks: declared
            .blocks
            .into_iter()
            .map(|block| FunctionBlockInfo {
                info: block.info,
                name: block.name,
            })
            .collect(),
    }
}

/// The protocol a port of `endpoint` speaks: MIDI 2.0 only where the service says that is the one
/// in use, never on no evidence.
pub(super) fn protocol_of(endpoint: &Endpoint) -> Protocol {
    match &endpoint.info {
        Ok(declared) if declared.protocol == Some(Protocol::Midi2) => Protocol::Midi2,
        _ => Protocol::Midi1,
    }
}

#[cfg(test)]
mod tests;
