//! Reading a peer's Endpoint: what the reader heard of it, repaired into an [`Endpoint`] the
//! model accepts, and the Endpoint of a peer taken as MIDI 1.0.

use tutti_ump::stream::{
    BlockDirection, Capabilities, Endpoint, EndpointInfoNotification, EndpointReader,
    FunctionBlock, FunctionBlockId, GroupRange, Protocols, StreamConfig,
};
use tutti_ump::{Field, MidiGroup, Protocol};

use super::{built, inferred_block, read_block, with_block};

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
/// Block as [`received_block`](super::received_block) says, with a static peer's inactive block read active;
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
