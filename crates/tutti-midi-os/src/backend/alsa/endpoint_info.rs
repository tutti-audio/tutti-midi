//! The sequencer's record of a UMP Endpoint as this crate's [`EndpointInfo`].

use tutti_alsa::EndpointInfo as Record;

use crate::EndpointInfo;

/// What the sequencer records of an Endpoint, as the types of this crate's API.
pub(super) fn from_record(record: Record) -> EndpointInfo {
    EndpointInfo {
        name: record.name,
        version: Some(record.info.version),
        static_function_blocks: record.info.static_function_blocks,
        number_of_function_blocks: record.info.number_of_function_blocks,
        protocols: record.info.protocols,
        rx_jr: record.info.rx_jr,
        tx_jr: record.info.tx_jr,
        protocol: Some(record.protocol),
        identity: record.device,
        product_instance_id: record.instance,
        blocks: record.blocks,
    }
}

#[cfg(test)]
mod tests;
