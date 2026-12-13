use tutti_ump::function_block::CiVersion;
use tutti_ump::reserved::Field;
use tutti_ump::stream::Protocol;
use tutti_ump::stream::{DiscoveryFilter, Stream, UmpVersion};
use tutti_ump::sysex8::MaxStreams;
use tutti_ump::{Message, MidiGroup};
use tutti_ump::{discovery, function_block, stream};

use super::*;
use crate::testing::answers;
use tutti_ump::stream::EndpointName;

/// What a receiver reads of a reported block, its `name` display text cut and cleaned.
fn received_block(
    info: &function_block::Info,
    name: Option<&str>,
) -> Option<(function_block::Id, function_block::Block)> {
    read_block(
        info,
        name.and_then(|name| BlockName::truncated(name).ok()),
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
    assert_eq!(b.ui_hint(), function_block::UiHint::Both);
    assert_eq!(*b, inferred_block());
    assert!(e.static_blocks());
    assert_eq!(e.configuration().protocol, Field::Value(Protocol::Midi1));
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
        function_block::GroupSpan::new(4).unwrap(),
        None,
    )
    .build()
    .unwrap();
    assert_eq!(
        e.capabilities(),
        discovery::Capabilities::new(discovery::Protocols::Both)
    );
    assert_eq!(e.configuration().protocol, Field::Value(Protocol::Midi1));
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
        Field::Value(function_block::Direction::Bidirectional)
    );
    assert_eq!(b.midi_ci_version, None);
    assert_eq!(
        (
            b.first_group.value().map(MidiGroup::get),
            b.groups_spanned.value().map(function_block::GroupSpan::get)
        ),
        (Some(0), Some(4))
    );
    assert_eq!(blocks.len(), 1);
}

/// The MIDI-CI version a local endpoint declares is the block's (§7.1.8).
#[test]
fn a_local_endpoint_declares_the_midi_ci_version_it_runs() {
    let ci = CiVersion::new(2).unwrap();
    let e = local_builder(
        discovery::Capabilities::new(discovery::Protocols::Midi2),
        function_block::GroupSpan::new(1).unwrap(),
        Some(ci),
    )
    .build()
    .unwrap();
    assert_eq!(e.blocks()[0].midi_ci(), Some(ci));
    assert_eq!(e.configuration().protocol, Field::Value(Protocol::Midi2));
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
        stream::BlockDiscovery {
            block: Field::Value(tutti_ump::stream::BlockSelect::All),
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
    ui_hint: function_block::UiHint,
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
        ui_hint: function_block::UiHint::Both,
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
        id: Field::from_raw(block.id),
        direction: Field::from_raw(block.direction),
        ui_hint: block.ui_hint,
        midi1: (block.midi1 != 0).then(|| Field::from_raw(block.midi1)),
        first_group: Field::from_raw(block.first_group),
        groups_spanned: Field::from_raw(block.groups_spanned),
        midi_ci_version: (block.midi_ci_version != 0)
            .then(|| Field::from_raw(block.midi_ci_version)),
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
        ui_hint: function_block::UiHint::Sender,
        ..os()
    });
    assert!(<(function_block::Id, function_block::Block)>::try_from(contradicting).is_err());
    let block = received(&contradicting).unwrap();
    assert_eq!(block.ui_hint(), function_block::UiHint::Unknown);
    assert_eq!(block.direction(), function_block::Direction::Input);

    for midi1 in [3, 1] {
        let spanning = read(OsFunctionBlock { midi1, ..os() });
        assert!(<(function_block::Id, function_block::Block)>::try_from(spanning).is_err());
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

fn heard(info: stream::EndpointInfo) -> discovery::Reader {
    let mut reader = discovery::Reader::new();
    reader.push(Stream::EndpointInfo(info));
    reader
}

fn declaring(midi1: bool, midi2: bool, rx_jr: bool) -> stream::EndpointInfo {
    stream::EndpointInfo {
        version: UmpVersion::V1_1,
        static_function_blocks: false,
        function_blocks: function_block::Count::new(0).unwrap().into(),
        protocols: discovery::Protocols::from_bits(midi1, midi2),
        rx_jr,
        tx_jr: false,
    }
}

/// A peer that declares neither Protocol has none to be in: it is read as MIDI 1.0.
#[test]
fn a_peer_that_declares_no_protocol_is_read_as_midi1() {
    let endpoint = peer_endpoint(
        &heard(declaring(false, false, false)),
        stream::Configuration::MIDI1,
    )
    .unwrap();
    assert_eq!(
        endpoint.capabilities(),
        discovery::Capabilities::new(discovery::Protocols::Midi1)
    );
}

/// The configuration in use is the truth on the link: capabilities that do not include it
/// are widened to it.
#[test]
fn capabilities_are_widened_to_what_is_in_use() {
    let in_use = stream::Configuration {
        protocol: Field::Value(Protocol::Midi2),
        rx_jr: true,
        tx_jr: false,
    };
    let endpoint = peer_endpoint(&heard(declaring(true, false, false)), in_use).unwrap();
    assert_eq!(endpoint.configuration(), in_use);
    assert_eq!(
        endpoint.capabilities(),
        discovery::Capabilities::new(discovery::Protocols::Both).rx_jr(true)
    );
}

/// Nothing is built before Endpoint Info is heard.
#[test]
fn no_endpoint_is_read_before_endpoint_info() {
    assert_eq!(
        peer_endpoint(&discovery::Reader::new(), stream::Configuration::MIDI1),
        None
    );
}
