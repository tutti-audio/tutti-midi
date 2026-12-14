//! Builds the UMP Endpoint description (M2-104 7.1) for your application and for MIDI 1.0
//! devices, which cannot describe themselves.
//!
//! The specification does not say which Protocol a new Endpoint starts in or what Endpoint a
//! MIDI 1.0 device has, so this module chooses: MIDI 1.0 if the Endpoint supports it, otherwise
//! MIDI 2.0; and one bidirectional Function Block on Group 1 for a MIDI 1.0 device. It also
//! reads a Function Block a device or the operating system reports when the report is
//! inconsistent. See [`local_builder`] and [`midi1_device`] to build, and [`peer::read`] to read
//! a peer.

use tutti_ump::Group;
use tutti_ump::function_block::MidiCiVersion;
use tutti_ump::stream::Protocol;
use tutti_ump::stream::{EndpointName, FunctionBlockName};
use tutti_ump::{discovery, function_block};

/// The Protocol an Endpoint of `capabilities` starts in: MIDI 1.0 when it supports it,
/// else MIDI 2.0. The spec names no initial Protocol; this is ours.
#[must_use]
pub(crate) const fn initial_protocol(capabilities: discovery::Capabilities) -> Protocol {
    if capabilities.protocols().contains(Protocol::Midi1) {
        Protocol::Midi1
    } else {
        Protocol::Midi2
    }
}

/// Returns a [`discovery::Builder`] for the Endpoint your application presents on a port that
/// covers `groups`.
///
/// The Endpoint supports `capabilities`, starts in MIDI 1.0 if it supports it (otherwise MIDI
/// 2.0) with JR Timestamps off, and has one static, active, bidirectional Function Block,
/// number 0, over `groups`. The block declares the MIDI-CI Message Version/Format `ci`
/// (M2-104 7.1.8: `None` is "none or unknown"). Add your identity and names to the builder
/// before building it.
pub fn local_builder(
    capabilities: discovery::Capabilities,
    groups: function_block::GroupRange,
    ci: Option<MidiCiVersion>,
) -> discovery::Builder {
    let block = function_block::Builder::new(function_block::Direction::Bidirectional, groups);
    let block = ci.map_or(block, |version| block.midi_ci(version));
    discovery::Endpoint::builder(capabilities, initial_protocol(capabilities))
        .static_function_blocks()
        .blocks(function_block::Count::ONE, |_| block)
}

/// The Function Block a MIDI 1.0 device is inferred to have: number 0, active,
/// bidirectional, Group 1 alone, a MIDI 1.0 port of unrestricted bandwidth, with a UI hint
/// of both.
///
/// # Panics
///
/// Never: a bidirectional block has every UI hint.
#[must_use]
pub(crate) const fn inferred_block() -> function_block::Block {
    let port = function_block::Builder::midi1_port(
        function_block::Direction::Bidirectional,
        Group::MIN,
        function_block::Midi1Bandwidth::Unrestricted,
    )
    .user_interface_hint(function_block::UserInterfaceHint::Both);
    match port.build() {
        Ok(block) => block,
        Err(_) => panic!("a bidirectional block has every UI hint"),
    }
}

/// Returns the Endpoint a MIDI 1.0 device is treated as.
///
/// A MIDI 1.0 device sends no Stream messages to describe itself, so the Endpoint is in the
/// MIDI 1.0 Protocol, has fixed Function Blocks, and has one: number 0, active, bidirectional,
/// on Group 1 alone, with unrestricted bandwidth. `name` is its Endpoint Name if you know one.
#[must_use]
pub fn midi1_device(name: Option<EndpointName>) -> discovery::Endpoint {
    let builder = discovery::Endpoint::builder(
        discovery::Capabilities::new(discovery::Protocols::Midi1),
        Protocol::Midi1,
    )
    .static_function_blocks();
    let builder = match name {
        Some(name) => builder.name(name),
        None => builder,
    };
    let builder = builder.blocks(function_block::Count::ONE, |_| inferred_block());
    peer::built(builder)
}

/// The Function Block `info` describes, with the number it is declared under, read as a
/// receiver reads what a device reports (§7.1.8), not as a caller who builds one:
/// `None` when a field the wire kept is out of range (a number above 31, a Group span off
/// the end) or the direction is reserved. A UI hint the direction rules out is read as
/// unknown, a reserved MIDI 1.0 value, or a port over several Groups, as not a port: the
/// block is still usable as MIDI 2.0. `<(function_block::Number, function_block::Block)>::try_from`
/// refuses all of it. A block of a peer
/// that declared its blocks static is read active whatever it says: §7.1.8 gives such an
/// Endpoint no inactive Function Block.
fn read_block(
    info: &function_block::Info,
    name: Option<FunctionBlockName>,
    peer_static: bool,
) -> Option<(function_block::Number, function_block::Block)> {
    let mut info = function_block::Info {
        active: info.active || peer_static,
        ..*info
    };
    // Each repair removes the refusal it answers, so each happens at most once.
    let (id, block) = loop {
        match <(function_block::Number, function_block::Block)>::try_from(info) {
            Ok(read) => break read,
            Err(function_block::Error::UserInterfaceHint(_)) => {
                info.user_interface_hint = function_block::UserInterfaceHint::Unknown
            }
            Err(
                function_block::Error::PortSpansGroups(_) | function_block::Error::ReservedMidi1(_),
            ) => {
                info.midi1 = None;
            }
            Err(_) => return None,
        }
    };
    Some((
        id,
        name.map_or(block, |name| {
            function_block::Builder::from(block)
                .name(name)
                .build()
                .expect("the block was read with its hint")
        }),
    ))
}

pub mod peer;

#[cfg(test)]
mod tests;
