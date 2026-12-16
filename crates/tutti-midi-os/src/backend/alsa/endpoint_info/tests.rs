use tutti_ump::Group;
use tutti_ump::discovery::{Capabilities, Protocols};
use tutti_ump::function_block::{Block, Direction, GroupRange};
use tutti_ump::stream::{EndpointName, Protocol};

use super::*;

fn groups(first: u8, span: u8) -> GroupRange {
    GroupRange::new(
        Group::new(first).unwrap(),
        GroupsSpanned::new(span).unwrap(),
    )
    .unwrap()
}

fn endpoint() -> Endpoint {
    Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi2)
        .name(tutti_ump::stream::EndpointName::new("Piano").unwrap())
        .block(Block::new(Direction::Bidirectional, groups(0, 2)))
        .block(Block::new(Direction::Input, groups(5, 1)))
        .static_function_blocks()
        .build()
        .unwrap()
}

/// What the Endpoint reports is what the record carries: the protocol in use, the Endpoint Info
/// (M2-104 section 7.1.2), the name, and each block's Function Block Info numbered by position.
#[test]
fn an_endpoint_becomes_the_record_the_sequencer_takes() {
    let (record, _) = to_record(&endpoint());
    assert_eq!(record.protocol, MaybeReserved::Value(Protocol::Midi2));
    assert_eq!(record.name.as_deref(), Some("Piano"));
    assert!(record.info.static_function_blocks);
    assert_eq!(record.info.protocols, Some(Protocols::Both));
    assert_eq!(
        record.info.number_of_function_blocks,
        MaybeReserved::Value(function_block::Count::new(2).unwrap())
    );
    let numbers: Vec<_> = record
        .blocks
        .iter()
        .map(|block| block.info.number)
        .collect();
    assert_eq!(
        numbers,
        [
            MaybeReserved::Value(function_block::Number::new(0).unwrap()),
            MaybeReserved::Value(function_block::Number::new(1).unwrap())
        ]
    );
    assert_eq!(
        record.blocks[1].info.direction,
        MaybeReserved::Value(Direction::Input)
    );
}

/// The record spans the Groups to the end of the last block's, at least one.
#[test]
fn the_record_spans_the_groups_of_the_blocks() {
    assert_eq!(
        to_record(&endpoint()).1.get(),
        6,
        "the second block ends at Group 6"
    );
    let bare = Endpoint::builder(Capabilities::new(Protocols::Midi1), Protocol::Midi1)
        .build()
        .unwrap();
    assert_eq!(to_record(&bare).1.get(), 1);
}

/// A name the Endpoint does not have is no name in the record.
#[test]
fn an_endpoint_with_no_name_has_none_in_the_record() {
    let bare = Endpoint::builder(Capabilities::new(Protocols::Midi1), Protocol::Midi1)
        .build()
        .unwrap();
    assert_eq!(to_record(&bare).0.name, None);
    assert_eq!(
        to_record(&bare).0.protocol,
        MaybeReserved::Value(Protocol::Midi1)
    );
    let named = Endpoint::builder(Capabilities::new(Protocols::Midi1), Protocol::Midi1)
        .name(EndpointName::new("x").unwrap())
        .build()
        .unwrap();
    assert_eq!(to_record(&named).0.name.as_deref(), Some("x"));
}

/// What the sequencer records comes out as the crate's own type, the same fields: the record of an
/// Endpoint read back is the Endpoint as it was made.
#[test]
fn a_record_read_back_is_the_endpoint_it_was_made_from() {
    let (record, _) = to_record(&endpoint());
    let info = from_record(record.clone());
    assert_eq!(info.name, record.name);
    assert_eq!(info.version, Some(record.info.version));
    assert_eq!(
        info.static_function_blocks,
        record.info.static_function_blocks
    );
    assert_eq!(
        info.number_of_function_blocks,
        record.info.number_of_function_blocks
    );
    assert_eq!(info.protocols, record.info.protocols);
    assert_eq!(
        (info.rx_jr, info.tx_jr),
        (record.info.rx_jr, record.info.tx_jr)
    );
    assert_eq!(info.protocol, Some(record.protocol));
    assert_eq!(info.identity, None);
    assert_eq!(info.product_instance_id, None);
    assert_eq!(info.blocks.len(), 2);
    assert_eq!(info.blocks[0].info, record.blocks[0].info);
    assert_eq!(info.blocks[0].name, record.blocks[0].name);
}
