//! What tutti decides about the UMP Endpoints it describes and reads (M2-104 §7.1), over
//! [`tutti_ump::stream::Endpoint`], which holds what the spec fixes.
//!
//! The spec names no initial Protocol, no Endpoint for a MIDI 1.0 device, and says nothing
//! of a peer that declares what it should not. This module is those choices: the Endpoint
//! an application presents ([`local_endpoint`]), the one a MIDI 1.0 device is inferred to
//! be ([`midi1_device`], [`inferred_block`]), the Protocol a new Endpoint starts in
//! ([`initial_protocol`]) and how a Function Block a device or an OS reports is read when
//! it does not hold together ([`received_block`]).

use tutti_midi_state::name_truncated;
use tutti_ump::stream::{
    BlockDirection, BlockError, BlockName, Capabilities, DeviceIdentity, Endpoint, EndpointBuilder,
    EndpointInfoNotification, EndpointName, EndpointReader, FunctionBlock, FunctionBlockId,
    FunctionBlockInfo, GroupRange, GroupSpan, Midi1Bandwidth, Midi1Port, ProductInstanceId,
    Protocols, StreamConfig, UiHint,
};
use tutti_ump::{CiVersion, Field, MidiGroup, Protocol};

/// Who an application is to its peers: the Device Identity, the Endpoint Name
/// and the Product Instance Id it declares (M2-104 §7.1.3 to §7.1.5), the parts
/// an [`Endpoint`] built from [`local_endpoint`] takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MidiIdentity {
    /// The Device Identity (M2-104 §7.1.3), which MIDI-CI Discovery also
    /// announces.
    pub device: DeviceIdentity,
    /// The Endpoint Name (M2-104 §7.1.4).
    pub name: EndpointName,
    /// The Product Instance Id (M2-104 §7.1.5), if there is one.
    pub instance: Option<ProductInstanceId>,
}

/// The Protocol an Endpoint of `capabilities` starts in: MIDI 1.0 when it supports it,
/// else MIDI 2.0. The spec names no initial Protocol; this is ours.
#[must_use]
pub const fn initial_protocol(capabilities: Capabilities) -> Protocol {
    if capabilities.protocols().contains(Protocol::Midi1) {
        Protocol::Midi1
    } else {
        Protocol::Midi2
    }
}

/// The builder of the Endpoint a MIDI application presents for a port over `groups` from
/// Group 1: it supports `capabilities`, starts in [`initial_protocol`] with JR Timestamps
/// off, and has one static, active, bidirectional Function Block, number 0, over those
/// Groups. The block declares the MIDI-CI Message Version/Format `ci` runs on it (M2-104
/// §7.1.8: `None` is "none or unknown"). The application adds its identity and names.
pub fn local_endpoint(
    capabilities: Capabilities,
    groups: GroupSpan,
    ci: Option<CiVersion>,
) -> EndpointBuilder {
    let range = from_group_1(groups);
    let block = FunctionBlock::new(BlockDirection::Bidirectional, range);
    let block = ci.map_or(block, |version| block.midi_ci(version));
    with_block(
        Endpoint::builder(capabilities, initial_protocol(capabilities)).static_blocks(),
        block,
    )
}

/// `groups` Groups from Group 1: at most 16, so never past Group 16.
fn from_group_1(groups: GroupSpan) -> GroupRange {
    GroupRange::new(MidiGroup::MIN, groups).expect("at most 16 Groups from Group 1")
}

/// `builder` with `block` as its next Function Block, for a builder that has fewer than 32.
fn with_block(builder: EndpointBuilder, block: FunctionBlock) -> EndpointBuilder {
    builder
        .block(block)
        .expect("a builder with fewer than 32 Function Blocks takes one more")
}

/// The Endpoint `builder` builds, for a builder of capabilities that include its Protocol
/// and JR Timestamps, and of no inactive block in a static Endpoint.
fn built(builder: EndpointBuilder) -> Endpoint {
    builder
        .build()
        .expect("the capabilities include the Protocol and JR in use, and no block of a static Endpoint is inactive")
}

/// The Function Block a MIDI 1.0 device is inferred to have: number 0, active,
/// bidirectional, Group 1 alone, a MIDI 1.0 port of unrestricted bandwidth, with a UI hint
/// of both.
#[must_use]
pub const fn inferred_block() -> FunctionBlock {
    let port = FunctionBlock::midi1_port(
        BlockDirection::Bidirectional,
        MidiGroup::MIN,
        Midi1Bandwidth::Unrestricted,
    );
    both(port)
}

/// `block`, a bidirectional one, with the UI hint of both.
const fn both(block: FunctionBlock) -> FunctionBlock {
    match block.ui_hint(UiHint::Both) {
        Ok(hinted) => hinted,
        Err(_) => panic!("a bidirectional block has every UI hint"),
    }
}

/// A MIDI 1.0 device: no Stream messages exist for it, so it is an Endpoint in the MIDI 1.0
/// Protocol, static, with the one [`inferred_block`].
#[must_use]
pub fn midi1_device(name: Option<EndpointName>) -> Endpoint {
    let builder =
        Endpoint::builder(Capabilities::new(Protocols::Midi1), Protocol::Midi1).static_blocks();
    let builder = match name {
        Some(name) => builder.name(name),
        None => builder,
    };
    built(with_block(builder, inferred_block()))
}

/// The Function Block `info` describes, with the number it is declared under, read as a
/// receiver reads what a device or an OS reports (§7.1.8), not as a caller who builds one:
/// `None` when a field the wire kept is out of range (a number above 31, a Group span off
/// the end) or the direction is reserved. A UI hint the direction rules out is read as
/// unknown, a reserved MIDI 1.0 value, or a port over several Groups, as not a port: the
/// block is still usable as MIDI 2.0. A `name` is display text: one over [`BlockName`]'s 91
/// bytes is cut, and one with a NUL or a Byte Order Mark is dropped, the block kept.
/// [`FunctionBlock::from_info`] refuses all of it.
#[must_use]
pub fn received_block(
    info: &FunctionBlockInfo,
    name: Option<&str>,
) -> Option<(FunctionBlockId, FunctionBlock)> {
    read_block(info, name.and_then(name_truncated), false)
}

/// The block `info` describes, repaired as [`received_block`] says. A block of a peer
/// that declared its blocks static is read active whatever it says: §7.1.8 gives such an
/// Endpoint no inactive Function Block.
fn read_block(
    info: &FunctionBlockInfo,
    name: Option<BlockName>,
    peer_static: bool,
) -> Option<(FunctionBlockId, FunctionBlock)> {
    let mut info = FunctionBlockInfo {
        active: info.active || peer_static,
        ..*info
    };
    // Each repair removes the refusal it answers, so each happens at most once.
    let (id, block) = loop {
        match FunctionBlock::from_info(&info) {
            Ok(read) => break read,
            Err(BlockError::UiHint(_)) => info.ui_hint = UiHint::Unknown,
            Err(BlockError::PortSpansGroups(_) | BlockError::ReservedMidi1(_)) => {
                info.midi1 = Field::Value(Midi1Port::No);
            }
            Err(_) => return None,
        }
    };
    Some((id, name.map_or(block, |name| block.name(name))))
}

/// The capabilities a peer's Endpoint Info declares. A peer that declares neither Protocol
/// is read as a MIDI 1.0 one: the spec gives such an Endpoint none to be in.
pub(crate) fn declared_capabilities(info: &EndpointInfoNotification) -> Capabilities {
    let protocols = Protocols::from_bits(info.midi1, info.midi2).unwrap_or(Protocols::Midi1);
    Capabilities::new(protocols)
        .receiving_jr(info.rx_jr)
        .sending_jr(info.tx_jr)
}

/// A Notification's configuration as the discoverer keeps it: a reserved Protocol is one it
/// cannot use, so it is MIDI 1.0 (ours; the spec only calls it reserved).
pub(crate) const fn settle_protocol(config: StreamConfig) -> StreamConfig {
    match config.protocol {
        Field::Reserved(_) => StreamConfig {
            protocol: Field::Value(Protocol::Midi1),
            ..config
        },
        Field::Value(_) => config,
    }
}

/// The Protocol `config` is in, a reserved one read as MIDI 1.0 as [`settle_protocol`] does.
/// An [`Endpoint`]'s own is never reserved, so for one this is its Protocol.
pub(crate) const fn protocol_in(config: StreamConfig) -> Protocol {
    match config.protocol {
        Field::Value(protocol) => protocol,
        Field::Reserved(_) => Protocol::Midi1,
    }
}

/// The Endpoint a peer declared, as `reader` heard it, in the configuration `active`
/// (settled by [`settle_protocol`]).
///
/// What the Endpoint model refuses is repaired, as a receiver reads a peer: a Function
/// Block as [`received_block`] says, with a static peer's inactive block read active;
/// capabilities that do not include what is in use are widened to it (the link is the
/// truth); and a block that is missing or cannot be read is an inactive placeholder, which
/// leaves the Endpoint no longer static, since a hole in a static set is not one.
///
/// `None` until Endpoint Info is heard.
pub(crate) fn peer_endpoint(reader: &EndpointReader, active: StreamConfig) -> Option<Endpoint> {
    let info = reader.info()?;
    let count = info.function_blocks.value()?;
    let protocol = protocol_in(active);
    let declared = declared_capabilities(info);
    let protocols = if declared.protocols().contains(protocol) {
        declared.protocols()
    } else {
        Protocols::Both
    };
    let capabilities = Capabilities::new(protocols)
        .receiving_jr(declared.receives_jr() || active.rx_jr)
        .sending_jr(declared.sends_jr() || active.tx_jr);
    let mut builder = Endpoint::builder(capabilities, protocol)
        .receiving_jr(active.rx_jr)
        .sending_jr(active.tx_jr);
    if let Some(identity) = reader.identity() {
        builder = builder.identity(*identity);
    }
    if let Some(name) = reader.name() {
        builder = builder.name(*name);
    }
    if let Some(id) = reader.instance_id() {
        builder = builder.instance_id(*id);
    }
    let peer_static = info.static_function_blocks;
    let mut holes = false;
    for id in (0..count.get()).filter_map(FunctionBlockId::new) {
        let read = reader.block_info(id).and_then(|held| {
            read_block(held, reader.block_name(id).copied(), peer_static).map(|(_, block)| block)
        });
        holes |= read.is_none();
        let block = read.unwrap_or_else(placeholder);
        builder = with_block(builder, block);
    }
    if peer_static && !holes {
        builder = builder.static_blocks();
    }
    Some(built(builder))
}

/// The block that stands for one a peer declared and did not send or sent unreadably: it
/// is inactive, so nothing is sent to it.
fn placeholder() -> FunctionBlock {
    FunctionBlock::new(BlockDirection::Input, GroupRange::single(MidiGroup::MIN)).active(false)
}

/// The Endpoint of a peer that is taken as a MIDI 1.0 device whatever it said: what the
/// reader heard of it (capabilities, identity and names) in the MIDI 1.0 Protocol with no
/// JR Timestamps, and the one [`inferred_block`] (MIDI 1.0 has no Function Block to
/// declare).
pub(crate) fn midi1_fallback(reader: &EndpointReader) -> Endpoint {
    let heard = reader.info().map(declared_capabilities);
    let protocols = match heard {
        Some(heard) if heard.protocols().contains(Protocol::Midi2) => Protocols::Both,
        _ => Protocols::Midi1,
    };
    let capabilities = heard.map_or(Capabilities::new(protocols), |heard| {
        Capabilities::new(protocols)
            .receiving_jr(heard.receives_jr())
            .sending_jr(heard.sends_jr())
    });
    let mut builder = Endpoint::builder(capabilities, Protocol::Midi1).static_blocks();
    if let Some(identity) = reader.identity() {
        builder = builder.identity(*identity);
    }
    if let Some(name) = reader.name() {
        builder = builder.name(*name);
    }
    if let Some(id) = reader.instance_id() {
        builder = builder.instance_id(*id);
    }
    built(with_block(builder, inferred_block()))
}

#[cfg(test)]
mod tests;
