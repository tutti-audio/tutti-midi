//! The sequencer's record of a UMP Endpoint as this crate's [`EndpointInfo`].

use tutti_alsa::EndpointInfo as Record;

use crate::EndpointInfo;

/// What the sequencer records of an Endpoint, as the types of this crate's API.
pub(super) fn from_record(record: Record) -> EndpointInfo {
    EndpointInfo {
        name: record.name,
        version: Some(record.info.version),
        has_static_function_blocks: record.info.static_function_blocks,
        number_of_function_blocks: record.info.number_of_function_blocks,
        protocols: record.info.protocols,
        can_receive_jr_timestamps: record.info.rx_jr,
        can_transmit_jr_timestamps: record.info.tx_jr,
        protocol: Some(record.protocol),
        identity: record.identity,
        product_instance_id: record.product_instance_id,
        blocks: record.blocks,
    }
}

#[cfg(test)]
mod tests;
