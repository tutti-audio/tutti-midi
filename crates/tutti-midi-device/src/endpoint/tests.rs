use tutti_ump::function_block::MidiCiVersion;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::Protocol;
use tutti_ump::stream::{DiscoveryFilter, Stream, UmpVersion};
use tutti_ump::sysex8::MaxStreams;
use tutti_ump::{Group, Message};
use tutti_ump::{discovery, function_block, stream};

use super::*;
use crate::testing::answers;
use tutti_ump::stream::EndpointName;

/// What a receiver reads of a reported block, its `name` display text cut and cleaned.
fn received_block(
    info: &function_block::Info,
    name: Option<&str>,
) -> Option<(function_block::Number, function_block::Block)> {
    read_block(
        info,
        name.and_then(|name| FunctionBlockName::truncated(name).ok()),
        false,
    )
}

fn info_filter() -> DiscoveryFilter {
    DiscoveryFilter {
        endpoint_info: true,
        device_identity: false,
        endpoint_name: false,
        product_instance_id: false,
        stream_configuration: false,
    }
}

/// The Protocol of a new Endpoint is MIDI 1.0 where it is supported, and MIDI 2.0 for an
/// Endpoint that supports only that: the spec names none, this is ours.
#[test]
fn a_new_endpoint_starts_in_midi1_where_it_can() {
    for (protocols, protocol) in [
        (discovery::Protocols::Midi1, Protocol::Midi1),
        (discovery::Protocols::Both, Protocol::Midi1),
        (discovery::Protocols::Midi2, Protocol::Midi2),
    ] {
        assert_eq!(
            initial_protocol(discovery::Capabilities::new(protocols)),
            protocol
        );
    }
}

/// Spec: m2-104/6.2#2, m2-104/6.2.1.1#1, m2-104/6.2#1
#[test]
fn a_midi1_device_has_one_inferred_block() {
    let e = midi1_device(EndpointName::new("Keystep").ok());
    let [b] = e.blocks() else {
        panic!("one block, not {}", e.blocks().len());
    };
    assert_eq!((b.groups().first().get(), b.groups().span().get()), (0, 1));
    assert!(b.active());
    assert_eq!(b.direction(), function_block::Direction::Bidirectional);
    assert_eq!(
        b.midi1(),
        Some(function_block::Midi1Bandwidth::Unrestricted)
    );
    assert_eq!(
        b.user_interface_hint(),
        function_block::UserInterfaceHint::Both
    );
    assert_eq!(*b, inferred_block());
    assert!(e.static_function_blocks());
    assert_eq!(
        e.configuration().protocol,
        MaybeReserved::Value(Protocol::Midi1)
    );
    assert_eq!(e.name().unwrap().as_str(), "Keystep");
    assert_eq!(
        e.capabilities(),
        discovery::Capabilities::new(discovery::Protocols::Midi1)
    );
}

/// Protocols, no JR Timestamps, one static, active, bidirectional block over
/// the Groups, which a discovery reports in the words of the spec.
/// Spec: m2-104/7.1.8#5
#[test]
fn a_local_endpoint_declares_one_static_block_over_its_groups() {
    let mut e = local_builder(
        discovery::Capabilities::new(discovery::Protocols::Both),
        function_block::GroupRange::new(Group::MIN, function_block::GroupsSpanned::new(4).unwrap())
            .unwrap(),
        None,
    )
    .build()
    .unwrap();
    assert_eq!(
        e.capabilities(),
        discovery::Capabilities::new(discovery::Protocols::Both)
    );
    assert_eq!(
        e.configuration().protocol,
        MaybeReserved::Value(Protocol::Midi1)
    );
    // Endpoint Info: version 1.1, static, one block, M2 and M1 set, no JR.
    let info = answers(&mut e, discovery(info_filter()));
    assert_eq!(info[0].words(), [0xF001_0101, 0x8100_0300, 0, 0]);
    let blocks = answers(&mut e, block_discovery());
    let Message::Stream(Stream::FunctionBlockInfo(b)) = blocks[0].decode().unwrap() else {
        panic!("a Function Block Info");
    };
    assert!(b.active);
    assert_eq!(
        b.direction,
        MaybeReserved::Value(function_block::Direction::Bidirectional)
    );
    assert_eq!(b.midi_ci_version, None);
    assert_eq!(
        (
            b.first_group.value().map(Group::get),
            b.groups_spanned
                .value()
                .map(function_block::GroupsSpanned::get)
        ),
        (Some(0), Some(4))
    );
    assert_eq!(blocks.len(), 1);
}

/// The MIDI-CI version a local endpoint declares is the block's (§7.1.8).
#[test]
fn a_local_endpoint_declares_the_midi_ci_version_it_runs() {
    let ci = MidiCiVersion::new(2).unwrap();
    let e = local_builder(
        discovery::Capabilities::new(discovery::Protocols::Midi2),
        function_block::GroupRange::single(Group::MIN),
        Some(ci),
    )
    .build()
    .unwrap();
    assert_eq!(e.blocks()[0].midi_ci(), Some(ci));
    assert_eq!(
        e.configuration().protocol,
        MaybeReserved::Value(Protocol::Midi2)
    );
}

fn discovery(filter: DiscoveryFilter) -> tutti_ump::Ump {
    tutti_ump::Ump::from(Message::Stream(Stream::EndpointDiscovery(
        stream::EndpointDiscovery {
            version: UmpVersion::V1_1,
            filter,
        },
    )))
}

fn block_discovery() -> tutti_ump::Ump {
    tutti_ump::Ump::from(Message::Stream(Stream::FunctionBlockDiscovery(
        stream::FunctionBlockDiscovery {
            block: MaybeReserved::Value(tutti_ump::stream::BlockSelect::All),
            filter: tutti_ump::stream::BlockFilter {
                info: true,
                name: false,
            },
        },
    )))
}

/// The numbers an OS reports of a Function Block, as raw bytes.
#[derive(Clone, Copy)]
struct OsFunctionBlock {
    active: bool,
    id: u8,
    direction: u8,
    user_interface_hint: function_block::UserInterfaceHint,
    midi1: u8,
    first_group: u8,
    groups_spanned: u8,
    midi_ci_version: u8,
    max_sysex8_streams: MaxStreams,
}

/// The numbers an OS holds of a block that holds together: block 3, Groups 4
/// and 5, bidirectional, a MIDI-CI version and two SysEx 8 streams.
fn os() -> OsFunctionBlock {
    OsFunctionBlock {
        active: true,
        id: 3,
        direction: 3,
        user_interface_hint: function_block::UserInterfaceHint::Both,
        midi1: 0,
        first_group: 4,
        groups_spanned: 2,
        midi_ci_version: 2,
        max_sysex8_streams: MaxStreams::new(2),
    }
}

/// The Function Block Info the OS numbers `block` read as.
fn read(block: OsFunctionBlock) -> function_block::Info {
    function_block::Info {
        active: block.active,
        number: MaybeReserved::from_raw(block.id),
        direction: MaybeReserved::from_raw(block.direction),
        user_interface_hint: block.user_interface_hint,
        midi1: (block.midi1 != 0).then(|| MaybeReserved::from_raw(block.midi1)),
        first_group: MaybeReserved::from_raw(block.first_group),
        groups_spanned: MaybeReserved::from_raw(block.groups_spanned),
        midi_ci_version: (block.midi_ci_version != 0)
            .then(|| MaybeReserved::from_raw(block.midi_ci_version)),
        max_sysex8_streams: block.max_sysex8_streams,
    }
}

fn info() -> function_block::Info {
    read(os())
}

/// `function_block::Block`'s `TryFrom<Info>` refuses (§7.1.8): a contradicting hint reads as unknown, a
/// reserved or multi-Group MIDI 1.0 port as not a port. What no block can hold
/// is still refused.
#[test]
fn the_wire_reading_repairs_what_from_info_refuses() {
    let received = |info: &function_block::Info| received_block(info, None).map(|(_, block)| block);
    let contradicting = read(OsFunctionBlock {
        direction: 1,
        user_interface_hint: function_block::UserInterfaceHint::Sender,
        ..os()
    });
    assert!(<(function_block::Number, function_block::Block)>::try_from(contradicting).is_err());
    let block = received(&contradicting).unwrap();
    assert_eq!(
        block.user_interface_hint(),
        function_block::UserInterfaceHint::Unknown
    );
    assert_eq!(block.direction(), function_block::Direction::Input);

    for midi1 in [3, 1] {
        let spanning = read(OsFunctionBlock { midi1, ..os() });
        assert!(<(function_block::Number, function_block::Block)>::try_from(spanning).is_err());
        assert_eq!(received(&spanning).unwrap().midi1(), None);
    }
    let one_group = read(OsFunctionBlock {
        midi1: 2,
        groups_spanned: 1,
        ..os()
    });
    assert_eq!(
        received(&one_group).unwrap().midi1(),
        Some(function_block::Midi1Bandwidth::Restricted)
    );
    for refused in [
        OsFunctionBlock { id: 32, ..os() },
        OsFunctionBlock {
            first_group: 16,
            ..os()
        },
        OsFunctionBlock {
            groups_spanned: 0,
            ..os()
        },
        OsFunctionBlock {
            direction: 0,
            ..os()
        },
    ] {
        assert_eq!(received(&read(refused)), None);
    }
}

/// A name an OS reports is display text: the block is kept whatever it holds.
/// One over 91 bytes is cut, and one with a NUL or a Byte Order Mark is
/// dropped while the block stays.
#[test]
fn received_keeps_the_block_whatever_its_name_holds() {
    let name =
        |text: &str| received_block(&info(), Some(text)).map(|(_, b)| b.name().as_str().to_owned());
    assert_eq!(name("Keys"), Some("Keys".to_owned()));
    assert_eq!(
        name("\u{FEFF}Keys"),
        Some(String::new()),
        "a BOM drops the name only"
    );
    assert_eq!(
        name("a\0b"),
        Some(String::new()),
        "a NUL drops the name only"
    );
    let (_, long) = received_block(&info(), Some(&"x".repeat(200))).unwrap();
    assert_eq!(long.name().as_str().len(), 91);
}
