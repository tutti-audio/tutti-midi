use tutti_midi_services::Error;
use tutti_ump::Group;
use tutti_ump::function_block::FunctionBlockInfo as BlockInfo;
use tutti_ump::function_block::{Block, Direction, GroupRange, GroupsSpanned, Info, Number};

use super::*;

fn binding_info(protocol: Option<Protocol>) -> binding::EndpointInfo {
    let block = Block::new(
        Direction::Bidirectional,
        GroupRange::new(Group::MIN, GroupsSpanned::MIN).unwrap(),
    );
    binding::EndpointInfo {
        report: EndpointReport {
            name: None,
            version: Some(tutti_ump::discovery::Endpoint::VERSION),
            static_function_blocks: false,
            number_of_function_blocks: MaybeReserved::Value(1.try_into().unwrap()),
            protocols: None,
            rx_jr: false,
            tx_jr: false,
            protocol: protocol.map(MaybeReserved::Value),
            identity: None,
            product_instance_id: None,
            blocks: vec![BlockInfo {
                info: Info::from((Number::new(0).unwrap(), &block)),
                name: Some("Block".to_owned()),
            }],
        },
        group_terminal_blocks: Vec::new(),
        discovery_complete: true,
    }
}

fn endpoint(info: Result<binding::EndpointInfo, Error>) -> Endpoint {
    Endpoint {
        id: "id".to_owned(),
        name: "Name".to_owned(),
        info,
    }
}

/// A port's protocol is the one the service agreed with the endpoint, and none before: not for an
/// endpoint that offers MIDI 2.0 and has agreed none yet, and not for one whose info could not be
/// read. Nothing is made up.
#[test]
fn a_ports_protocol_is_the_one_the_service_agreed_and_none_before() {
    assert_eq!(
        protocol_of(&endpoint(Ok(binding_info(Some(Protocol::Midi2))))),
        Some(Protocol::Midi2)
    );
    assert_eq!(
        protocol_of(&endpoint(Ok(binding_info(Some(Protocol::Midi1))))),
        Some(Protocol::Midi1)
    );
    assert_eq!(protocol_of(&endpoint(Ok(binding_info(None)))), None);
    assert_eq!(protocol_of(&endpoint(Err(Error::Closed))), None);
}

/// A port's protocols are the ones the endpoint supports, as its info says, and none where the info
/// could not be read.
#[test]
fn a_ports_protocols_are_the_ones_its_endpoint_supports() {
    let mut info = binding_info(None);
    info.report.protocols = Some(Protocols::Both);
    assert_eq!(protocols_of(&endpoint(Ok(info))), Some(Protocols::Both));
    assert_eq!(protocols_of(&endpoint(Err(Error::Closed))), None);
}

/// What the service reports is carried unchecked: the name, the protocol in use, the blocks with
/// their names; an empty name is none.
#[test]
fn what_the_service_reports_is_carried_unchecked() {
    let info = report_of("Name", binding_info(Some(Protocol::Midi2)));
    assert_eq!(info.name.as_deref(), Some("Name"));
    assert_eq!(info.protocol, Some(MaybeReserved::Value(Protocol::Midi2)));
    assert_eq!(info.blocks.len(), 1);
    assert_eq!(info.blocks[0].name.as_deref(), Some("Block"));
    assert_eq!(report_of("", binding_info(None)).name, None);
    assert_eq!(report_of("x", binding_info(None)).protocol, None);
}
