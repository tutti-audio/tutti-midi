//! `read`: what tutti makes of a peer's declaration that the Endpoint model refuses, and of one
//! that never came.

use super::*;
use crate::testing::{full, id, peer as device};
use tutti_ump::Form;
use tutti_ump::Group;
use tutti_ump::discovery::ExitStatus;
use tutti_ump::stream::{EndpointInfo, FunctionBlockNamePacket, Stream, UmpVersion};
use tutti_ump::sysex8::MaxStreams;

fn declaring(blocks: u8, is_static: bool, protocols: Option<discovery::Protocols>) -> EndpointInfo {
    EndpointInfo {
        version: UmpVersion::V1_1,
        static_function_blocks: is_static,
        number_of_function_blocks: function_block::Count::new(blocks).unwrap().into(),
        protocols,
        rx_jr: false,
        tx_jr: false,
    }
}

fn configuration(protocol: impl Into<MaybeReserved<Protocol>>, rx_jr: bool, tx_jr: bool) -> Stream {
    Stream::ConfigurationNotification(stream::Configuration {
        protocol: protocol.into(),
        rx_jr,
        tx_jr,
    })
}

fn block_info(n: u8) -> function_block::Info {
    function_block::Info {
        active: true,
        number: id(n).into(),
        direction: MaybeReserved::Value(function_block::Direction::Input),
        user_interface_hint: function_block::UserInterfaceHint::Receiver,
        midi1: None,
        first_group: Group::new(n).unwrap().into(),
        groups_spanned: function_block::GroupsSpanned::new(1).unwrap().into(),
        midi_ci_version: None,
        max_sysex8_streams: MaxStreams::new(0),
    }
}

fn empty_name(n: u8) -> Stream {
    Stream::FunctionBlockName(FunctionBlockNamePacket {
        block: id(n).into(),
        form: Form::Complete,
        bytes: [0; 13],
    })
}

/// What a reader holds after a peer declared `blocks` blocks of which `info` is the first, in
/// MIDI 1.0.
fn heard_block(blocks: u8, is_static: bool, info: function_block::Info) -> discovery::Reader {
    let mut reader = discovery::Reader::new();
    reader.push(Stream::EndpointInfo(declaring(
        blocks,
        is_static,
        Some(discovery::Protocols::Both),
    )));
    reader.push(configuration(Protocol::Midi1, false, false));
    reader.push(Stream::FunctionBlockInfo(info));
    reader.push(empty_name(0));
    reader
}

/// Block 0 of the Endpoint read from a peer that declared one block, `info`.
fn block_of(is_static: bool, info: function_block::Info) -> function_block::Block {
    let endpoint = read(&heard_block(1, is_static, info), ExitStatus::Finished);
    *endpoint.block(id(0)).unwrap()
}

/// §7.1.8: a static Endpoint has no inactive Function Blocks, each having the bit set: a block
/// it sent inactive is read active. An Endpoint that is not static may.
/// Spec: m2-104/7.1.8#1
#[test]
fn a_static_endpoints_inactive_block_is_read_active() {
    let inactive = function_block::Info {
        active: false,
        ..block_info(0)
    };
    assert!(block_of(true, inactive).active());
    assert!(!block_of(false, inactive).active());
}

/// §7.1.8: a hint the direction rules out is read as undeclared, and the block is kept.
#[test]
fn a_hint_the_direction_rules_out_is_read_as_unknown() {
    let hinted = |direction, user_interface_hint| {
        block_of(
            true,
            function_block::Info {
                direction: MaybeReserved::Value(direction),
                user_interface_hint,
                ..block_info(0)
            },
        )
        .user_interface_hint()
    };
    assert_eq!(
        hinted(
            function_block::Direction::Output,
            function_block::UserInterfaceHint::Receiver
        ),
        function_block::UserInterfaceHint::Unknown
    );
    assert_eq!(
        hinted(
            function_block::Direction::Input,
            function_block::UserInterfaceHint::Sender
        ),
        function_block::UserInterfaceHint::Unknown
    );
    assert_eq!(
        hinted(
            function_block::Direction::Output,
            function_block::UserInterfaceHint::Sender
        ),
        function_block::UserInterfaceHint::Sender
    );
}

/// §7.1.8: a MIDI 1.0 Port spans exactly one Group: a block that says both is read as a block of
/// the Endpoint's protocol, not as a port.
#[test]
fn a_midi1_port_over_several_groups_is_read_as_a_plain_block() {
    let port = |span: u8| function_block::Info {
        midi1: Some(MaybeReserved::Value(
            function_block::Midi1Bandwidth::Unrestricted,
        )),
        groups_spanned: function_block::GroupsSpanned::new(span).unwrap().into(),
        ..block_info(0)
    };
    assert_eq!(block_of(true, port(2)).midi1(), None);
    assert_eq!(
        block_of(true, port(1)).midi1(),
        Some(function_block::Midi1Bandwidth::Unrestricted)
    );
}

/// A block whose Info never arrived is an inactive placeholder, which leaves a static peer's
/// Endpoint no longer static, since a hole in a static set is not one.
#[test]
fn a_block_that_never_came_is_an_inactive_placeholder_and_the_endpoint_is_not_static() {
    let endpoint = read(&heard_block(2, true, block_info(0)), ExitStatus::Finished);
    assert_eq!(
        endpoint.configuration().protocol,
        MaybeReserved::Value(Protocol::Midi1)
    );
    assert_eq!(
        endpoint.number_of_function_blocks(),
        function_block::Count::new(2).unwrap()
    );
    assert!(endpoint.block(id(0)).unwrap().active());
    assert!(!endpoint.block(id(1)).unwrap().active());
    assert!(!endpoint.static_function_blocks());
}

/// A block whose Info came and whose Name did not has an empty name.
#[test]
fn a_block_that_sent_no_name_has_an_empty_one() {
    let mut reader = discovery::Reader::new();
    reader.push(Stream::EndpointInfo(declaring(
        1,
        true,
        Some(discovery::Protocols::Both),
    )));
    reader.push(configuration(Protocol::Midi1, false, false));
    reader.push(Stream::FunctionBlockInfo(block_info(0)));
    let endpoint = read(&reader, ExitStatus::Finished);
    assert_eq!(endpoint.block(id(0)).unwrap().name().as_str(), "");
    assert!(endpoint.static_function_blocks());
}

/// A reserved Protocol in a Notification is one the link cannot use: it is read as MIDI 1.0.
#[test]
fn a_reserved_protocol_in_a_notification_is_read_as_midi1() {
    let mut reader = discovery::Reader::new();
    reader.push(Stream::EndpointInfo(declaring(
        0,
        true,
        Some(discovery::Protocols::Both),
    )));
    reader.push(configuration(MaybeReserved::from_raw(9), true, true));
    let endpoint = read(&reader, ExitStatus::Finished);
    assert_eq!(
        endpoint.configuration().protocol,
        MaybeReserved::Value(Protocol::Midi1)
    );
}

/// The configuration in use is the truth on the link: capabilities that do not include it are
/// widened to it.
#[test]
fn capabilities_are_widened_to_what_is_in_use() {
    let in_use = stream::Configuration {
        protocol: MaybeReserved::Value(Protocol::Midi2),
        rx_jr: true,
        tx_jr: false,
    };
    let mut reader = discovery::Reader::new();
    reader.push(Stream::EndpointInfo(declaring(
        0,
        false,
        Some(discovery::Protocols::Midi1),
    )));
    reader.push(Stream::ConfigurationNotification(in_use));
    let endpoint = read(&reader, ExitStatus::Finished);
    assert_eq!(endpoint.configuration(), in_use);
    assert_eq!(
        endpoint.capabilities(),
        discovery::Capabilities::builder(discovery::Protocols::Both)
            .receive_jr_timestamps(true)
            .build()
    );
}

/// An Endpoint Info that declares neither Protocol gives the Endpoint none to be in: it is read
/// as MIDI 1.0, keeping the JR Timestamps it declared.
#[test]
fn a_peer_that_declares_no_protocol_is_read_as_midi1() {
    let mut reader = discovery::Reader::new();
    reader.push(Stream::EndpointInfo(EndpointInfo {
        rx_jr: true,
        ..declaring(0, true, None)
    }));
    let endpoint = read(&reader, ExitStatus::NoProtocol);
    assert_eq!(
        endpoint.configuration().protocol,
        MaybeReserved::Value(Protocol::Midi1)
    );
    assert_eq!(
        endpoint.capabilities(),
        discovery::Capabilities::builder(discovery::Protocols::Midi1)
            .receive_jr_timestamps(true)
            .build()
    );
    assert_eq!(endpoint.blocks(), [inferred_block()]);
}

/// A peer that never answered is a MIDI 1.0 device with its one inferred block (M2-104
/// Appendix I).
/// Spec: m2-104/6.2#2, m2-104/6.2.1.1#1
#[test]
fn a_silent_peer_is_a_midi1_device_with_one_inferred_block() {
    let endpoint = read(&discovery::Reader::new(), ExitStatus::Unanswered);
    let configuration = endpoint.configuration();
    assert_eq!(
        configuration.protocol,
        MaybeReserved::Value(Protocol::Midi1)
    );
    assert!(!configuration.rx_jr && !configuration.tx_jr);
    assert_eq!(
        endpoint.capabilities(),
        discovery::Capabilities::new(discovery::Protocols::Midi1)
    );
    assert_eq!(endpoint.blocks().len(), 1);
    assert_eq!(
        endpoint.block(id(0)).unwrap().midi1(),
        Some(function_block::Midi1Bandwidth::Unrestricted)
    );
}

/// A peer that told us something but never its Stream Configuration is not one we know the
/// Protocol of: MIDI 1.0, keeping what it did say.
#[test]
fn a_peer_that_never_notified_its_configuration_is_midi1_with_its_name() {
    let mut peer = device();
    let mut reader = discovery::Reader::new();
    let discovery = Stream::EndpointDiscovery(stream::EndpointDiscovery {
        version: UmpVersion::V1_1,
        filter: stream::DiscoveryFilter {
            endpoint_info: true,
            device_identity: false,
            endpoint_name: true,
            product_instance_id: false,
            stream_configuration: false,
        },
    });
    for reply in peer.respond(discovery).into_iter().flatten() {
        reader.push(reply);
    }
    let endpoint = read(&reader, ExitStatus::Unanswered);
    assert_eq!(
        endpoint.configuration().protocol,
        MaybeReserved::Value(Protocol::Midi1)
    );
    assert_eq!(
        endpoint.name().unwrap().as_str(),
        "A long endpoint name of 40 characters!"
    );
}

/// A Request nobody answered is also a MIDI 1.0 device, though the peer's capabilities say
/// MIDI 2.0.
#[test]
fn an_unanswered_request_is_midi1_though_the_peer_supports_midi2() {
    let mut reader = discovery::Reader::new();
    reader.push(Stream::EndpointInfo(declaring(
        0,
        true,
        Some(discovery::Protocols::Both),
    )));
    reader.push(configuration(Protocol::Midi1, false, false));
    let endpoint = read(&reader, ExitStatus::Unanswered);
    assert_eq!(
        endpoint.configuration().protocol,
        MaybeReserved::Value(Protocol::Midi1)
    );
    assert!(
        endpoint
            .capabilities()
            .protocols()
            .contains(Protocol::Midi2)
    );
}

/// A `Finished` ending whose Endpoint Info was never heard is read as an unanswered peer: the
/// function is total.
#[test]
fn a_negotiated_ending_with_nothing_heard_is_read_as_unanswered() {
    let empty = discovery::Reader::new();
    assert_eq!(
        read(&empty, ExitStatus::Finished),
        read(&empty, ExitStatus::Unanswered)
    );
}

/// The capabilities of a full Endpoint survive a round trip through what a peer says of itself.
#[test]
fn a_well_formed_peer_is_read_as_it_declared() {
    let mut peer = device();
    let mut reader = discovery::Reader::new();
    for request in [
        Stream::EndpointDiscovery(stream::EndpointDiscovery {
            version: UmpVersion::V1_1,
            filter: stream::DiscoveryFilter::ALL,
        }),
        Stream::FunctionBlockDiscovery(stream::FunctionBlockDiscovery {
            block: MaybeReserved::Value(stream::BlockSelect::All),
            filter: stream::BlockFilter::ALL,
        }),
    ] {
        for reply in peer.respond(request).into_iter().flatten() {
            reader.push(reply);
        }
    }
    let endpoint = read(&reader, ExitStatus::Finished);
    assert_eq!(endpoint, device());
    assert_eq!(endpoint.capabilities(), full());
}
