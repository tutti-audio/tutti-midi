//! The sequencer's record of a UMP Endpoint as this crate's [`EndpointInfo`], and a published
//! [`Endpoint`] as the record the sequencer takes.

use tutti_alsa::{EndpointInfo as Record, FunctionBlockInfo as BlockRecord};
use tutti_ump::discovery::Endpoint;
use tutti_ump::function_block::{self, GroupsSpanned};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream;

use crate::{EndpointInfo, FunctionBlockInfo};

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
        blocks: record
            .blocks
            .into_iter()
            .map(|block| FunctionBlockInfo {
                info: block.info,
                name: block.name,
            })
            .collect(),
    }
}

/// The record the sequencer takes for `endpoint` (`snd_seq_create_ump_endpoint`), and the number
/// of Groups it spans: the end of the last Group of any block, at least one.
pub(super) fn to_record(endpoint: &Endpoint) -> (Record, GroupsSpanned) {
    let capabilities = endpoint.capabilities();
    let blocks: Vec<BlockRecord> = endpoint
        .number_of_function_blocks()
        .ids()
        .zip(endpoint.blocks())
        .map(|(number, block)| BlockRecord {
            info: function_block::Info::from((number, block)),
            name: Some(block.name().as_str().to_owned()).filter(|name| !name.is_empty()),
        })
        .collect();
    let groups = endpoint
        .blocks()
        .iter()
        .map(|block| block.groups().first().get() + block.groups().span().get())
        .max()
        .and_then(GroupsSpanned::new)
        .unwrap_or(GroupsSpanned::MIN);
    let record = Record {
        protocol: endpoint.configuration().protocol,
        info: stream::EndpointInfo {
            version: Endpoint::VERSION,
            static_function_blocks: endpoint.static_function_blocks(),
            number_of_function_blocks: MaybeReserved::Value(endpoint.number_of_function_blocks()),
            protocols: Some(capabilities.protocols()),
            rx_jr: capabilities.receive_jr_timestamps(),
            tx_jr: capabilities.transmit_jr_timestamps(),
        },
        name: endpoint.name().map(|name| name.as_str().to_owned()),
        device: endpoint.identity().cloned(),
        instance: endpoint.product_instance_id().cloned(),
        blocks,
    };
    (record, groups)
}

#[cfg(test)]
mod tests;
