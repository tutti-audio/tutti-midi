//! Values the unit tests share: a Function Block, an identity, the capabilities of a full
//! Endpoint and a peer Endpoint with every optional part.

use tutti_ump::stream::{
    BlockDirection, BlockName, Capabilities, DeviceIdentity, Endpoint, EndpointName, FunctionBlock,
    FunctionBlockId, GroupRange, GroupSpan, ProductInstanceId, Protocols, SoftwareRevision,
};
use tutti_ump::{CiVersion, ManufacturerId, Message, MidiGroup, Protocol, U7, Ump};

/// Function Block number `n`.
pub(crate) fn id(n: u8) -> FunctionBlockId {
    FunctionBlockId::new(n).unwrap()
}

/// The Groups `span` of them from Group `first` (0 is Group 1).
pub(crate) fn groups(first: u8, span: u8) -> GroupRange {
    GroupRange::new(
        MidiGroup::new(first).unwrap(),
        GroupSpan::new(span).unwrap(),
    )
    .unwrap()
}

/// An active, bidirectional block over `span` Groups from `first`, named `name`.
pub(crate) fn block(first: u8, span: u8, name: &str) -> FunctionBlock {
    FunctionBlock::new(BlockDirection::Bidirectional, groups(first, span))
        .name(BlockName::new(name).unwrap())
}

/// A Device Identity.
pub(crate) fn identity() -> DeviceIdentity {
    let u = |n| U7::new(n).unwrap();
    DeviceIdentity {
        manufacturer: ManufacturerId::new(0xA109).unwrap(),
        family: [u(1), u(2)],
        model: [u(3), u(4)],
        revision: SoftwareRevision::from([u(5), u(6), u(7), u(8)]),
    }
}

/// Both Protocols and JR Timestamps both ways.
pub(crate) fn full() -> Capabilities {
    Capabilities::new(Protocols::Both)
        .receiving_jr(true)
        .sending_jr(true)
}

/// A MIDI 2.0 device with every optional part and two static blocks, in MIDI 1.0 with JR
/// off.
pub(crate) fn peer() -> Endpoint {
    Endpoint::builder(full(), Protocol::Midi1)
        .identity(identity())
        .name(EndpointName::new("A long endpoint name of 40 characters!").unwrap())
        .instance_id(ProductInstanceId::new("SERIAL-0123456789-ABCDEFGHIJ").unwrap())
        .static_blocks()
        .block(block(0, 1, "Keys"))
        .unwrap()
        .block(
            block(1, 2, "A function block name past thirteen bytes")
                .midi_ci(CiVersion::new(2).unwrap())
                .max_sysex8_streams(tutti_ump::sysex::Sysex8StreamCount::new(2)),
        )
        .unwrap()
        .build()
        .unwrap()
}

/// What `peer` answers to the message `packet`.
pub(crate) fn answers(peer: &mut Endpoint, packet: Ump) -> Vec<Ump> {
    let Message::Stream(stream) = packet.decode().unwrap() else {
        panic!("a Stream message");
    };
    peer.respond(stream).into_iter().collect()
}
