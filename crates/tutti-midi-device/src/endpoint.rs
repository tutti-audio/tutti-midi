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
    EndpointName, FunctionBlock, FunctionBlockId, FunctionBlockInfo, GroupRange, GroupSpan,
    Midi1Bandwidth, Midi1Port, ProductInstanceId, Protocols, UiHint,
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

mod peer;

pub(crate) use peer::{
    declared_capabilities, midi1_fallback, peer_endpoint, protocol_in, settle_protocol,
};

#[cfg(test)]
mod tests;
