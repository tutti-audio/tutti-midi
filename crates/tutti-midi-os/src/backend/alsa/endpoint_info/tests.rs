use tutti_ump::Group;
use tutti_ump::discovery::Protocols;
use tutti_ump::function_block::{
    Block, Count, Direction, FunctionBlockInfo, GroupRange, Info, Number,
};
use tutti_ump::midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
use tutti_ump::midi1::sysex::ManufacturerId;
use tutti_ump::midi1::{U7, U14};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{self, ProductInstanceId, Protocol, UmpVersion};

use super::*;

/// What the sequencer records comes out as the crate's own type, field by field.
#[test]
fn a_record_is_carried_whole() {
    let info = stream::EndpointInfo {
        version: UmpVersion { major: 1, minor: 2 },
        static_function_blocks: true,
        number_of_function_blocks: MaybeReserved::Value(Count::new(1).unwrap()),
        protocols: Some(Protocols::Both),
        rx_jr: true,
        tx_jr: false,
    };
    let block = Block::new(Direction::Input, GroupRange::single(Group::new(5).unwrap()));
    let blocks = vec![FunctionBlockInfo {
        info: Info::from((Number::new(0).unwrap(), &block)),
        name: Some("Keys".to_owned()),
    }];
    let identity = IdentityReply {
        manufacturer: ManufacturerId::NON_COMMERCIAL,
        family_code: U14::MIN,
        family_member_code: U14::CENTER,
        software_revision_level: SoftwareRevisionLevel::from([U7::MIN; 4]),
    };
    let instance = ProductInstanceId::new("SN-1").unwrap();
    let read = from_record(Record {
        protocol: MaybeReserved::Value(Protocol::Midi2),
        info,
        name: Some("Piano".to_owned()),
        identity: Some(identity),
        product_instance_id: Some(instance),
        blocks: blocks.clone(),
    });
    assert_eq!(read.name.as_deref(), Some("Piano"));
    assert_eq!(read.version, Some(info.version));
    assert!(read.has_static_function_blocks);
    assert_eq!(
        read.number_of_function_blocks,
        info.number_of_function_blocks
    );
    assert_eq!(read.protocols, Some(Protocols::Both));
    assert_eq!(
        (
            read.can_receive_jr_timestamps,
            read.can_transmit_jr_timestamps
        ),
        (true, false)
    );
    assert_eq!(read.protocol, Some(MaybeReserved::Value(Protocol::Midi2)));
    assert_eq!(read.identity, Some(identity));
    assert_eq!(read.product_instance_id, Some(instance));
    assert_eq!(read.blocks, blocks);
}
