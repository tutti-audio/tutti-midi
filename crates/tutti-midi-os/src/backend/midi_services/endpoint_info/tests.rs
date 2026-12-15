use tutti_midi_services::{Error, FunctionBlockInfo as BlockInfo};
use tutti_ump::Group;
use tutti_ump::function_block::{Block, Direction, GroupRange, GroupsSpanned, Info, Number};
use tutti_ump::stream::EndpointInfo as Stream;

use super::*;

fn declared(protocol: Option<Protocol>) -> Declared {
    let block = Block::new(
        Direction::Bidirectional,
        GroupRange::new(Group::MIN, GroupsSpanned::MIN).unwrap(),
    );
    Declared {
        info: Stream {
            version: tutti_ump::discovery::Endpoint::VERSION,
            static_function_blocks: false,
            number_of_function_blocks: MaybeReserved::Value(1.try_into().unwrap()),
            protocols: None,
            rx_jr: false,
            tx_jr: false,
        },
        blocks: vec![BlockInfo {
            info: Info::from((Number::new(0).unwrap(), &block)),
            name: Some("Block".to_owned()),
        }],
        identity: None,
        product_instance_id: None,
        group_terminal_blocks: Vec::new(),
        protocol,
        discovery_complete: true,
    }
}

fn endpoint(info: Result<Declared, Error>) -> Endpoint {
    Endpoint {
        id: "id".to_owned(),
        name: "Name".to_owned(),
        info,
    }
}

/// A port is MIDI 2.0 only where the service says that is the protocol in use: not for an endpoint
/// that offers it, not for one that agreed none yet, and not for one whose declaration could not be
/// read.
#[test]
fn a_port_is_midi2_only_where_the_service_says_so() {
    assert_eq!(
        protocol_of(&endpoint(Ok(declared(Some(Protocol::Midi2))))),
        Protocol::Midi2
    );
    assert_eq!(
        protocol_of(&endpoint(Ok(declared(Some(Protocol::Midi1))))),
        Protocol::Midi1
    );
    assert_eq!(protocol_of(&endpoint(Ok(declared(None)))), Protocol::Midi1);
    assert_eq!(protocol_of(&endpoint(Err(Error::Closed))), Protocol::Midi1);
}

/// What the service declares is carried unchecked: the name, the protocol in use, the blocks with
/// their names; an empty name is none.
#[test]
fn what_the_service_declares_is_carried_unchecked() {
    let info = from_declared("Name", declared(Some(Protocol::Midi2)));
    assert_eq!(info.name.as_deref(), Some("Name"));
    assert_eq!(info.protocol, Some(MaybeReserved::Value(Protocol::Midi2)));
    assert_eq!(info.blocks.len(), 1);
    assert_eq!(info.blocks[0].name.as_deref(), Some("Block"));
    assert_eq!(from_declared("", declared(None)).name, None);
    assert_eq!(from_declared("x", declared(None)).protocol, None);
}
