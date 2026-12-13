//! Values the unit tests share: a Function Block, an identity, the capabilities of a full
//! Endpoint and a peer Endpoint with every optional part.

use tutti_midi1::U7;
use tutti_midi1::identity::{DeviceIdentity, SoftwareRevision};
use tutti_midi1::sysex::ManufacturerId;
use tutti_ump::function_block::CiVersion;
use tutti_ump::stream::Protocol;
use tutti_ump::stream::{BlockName, EndpointName, ProductInstanceId};
use tutti_ump::{Message, MidiGroup, Ump};
use tutti_ump::{discovery, function_block};

/// Function Block number `n`.
pub(crate) fn id(n: u8) -> function_block::Id {
    function_block::Id::new(n).unwrap()
}

/// The Groups `span` of them from Group `first` (0 is Group 1).
pub(crate) fn groups(first: u8, span: u8) -> function_block::GroupRange {
    function_block::GroupRange::new(
        MidiGroup::new(first).unwrap(),
        function_block::GroupSpan::new(span).unwrap(),
    )
    .unwrap()
}

/// An active, bidirectional block over `span` Groups from `first`, named `name`.
pub(crate) fn block(first: u8, span: u8, name: &str) -> function_block::Builder {
    function_block::Builder::new(
        function_block::Direction::Bidirectional,
        groups(first, span),
    )
    .name(BlockName::new(name).unwrap())
}

/// A Device Identity.
pub(crate) fn identity() -> DeviceIdentity {
    let u = |n| U7::new(n).unwrap();
    DeviceIdentity {
        manufacturer: ManufacturerId::new([0x00, 0x21, 0x09]).unwrap(),
        family: [u(1), u(2)],
        model: [u(3), u(4)],
        revision: SoftwareRevision::from([u(5), u(6), u(7), u(8)]),
    }
}

/// Both Protocols and JR Timestamps both ways.
pub(crate) fn full() -> discovery::Capabilities {
    discovery::Capabilities::builder(discovery::Protocols::Both)
        .receive_jr_timestamps(true)
        .transmit_jr_timestamps(true)
        .build()
}

/// A MIDI 2.0 device with every optional part and two static blocks, in MIDI 1.0 with JR
/// off.
pub(crate) fn peer() -> discovery::Endpoint {
    discovery::Endpoint::builder(full(), Protocol::Midi1)
        .identity(identity())
        .name(EndpointName::new("A long endpoint name of 40 characters!").unwrap())
        .instance_id(ProductInstanceId::new("SERIAL-0123456789-ABCDEFGHIJ").unwrap())
        .static_blocks()
        .block(block(0, 1, "Keys"))
        .block(
            block(1, 2, "A function block name past thirteen bytes")
                .midi_ci(CiVersion::new(2).unwrap())
                .max_sysex8_streams(tutti_ump::sysex8::MaxStreams::new(2)),
        )
        .build()
        .unwrap()
}

/// What `peer` answers to the message `packet`.
pub(crate) fn answers(peer: &mut discovery::Endpoint, packet: Ump) -> Vec<Ump> {
    let Message::Stream(stream) = packet.decode().unwrap() else {
        panic!("a Stream message");
    };
    peer.respond(stream).into_iter().flatten().collect()
}

/// The address of `channel` on `group`.
pub(crate) const fn at(group: u8, channel: u8) -> tutti_ump::Address {
    tutti_ump::Address {
        group: MidiGroup::new(group).unwrap(),
        channel: tutti_midi1::MidiChannel::new(channel).unwrap(),
    }
}
