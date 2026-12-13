//! Reading a peer's Endpoint: what the reader heard of it, repaired into an [`discovery::Endpoint`] the
//! model accepts, and the Endpoint of a peer taken as MIDI 1.0.

use tutti_ump::MidiGroup;
use tutti_ump::reserved::Field;
use tutti_ump::stream::Protocol;
use tutti_ump::{discovery, function_block, stream};

use super::{inferred_block, read_block};

/// The capabilities a peer's Endpoint Info declares. A peer that declares neither Protocol
/// is read as a MIDI 1.0 one: the spec gives such an Endpoint none to be in.
pub(crate) fn declared_capabilities(info: &stream::EndpointInfo) -> discovery::Capabilities {
    discovery::Capabilities::declared(info).unwrap_or_else(|| {
        discovery::Capabilities::new(discovery::Protocols::Midi1)
            .rx_jr(info.rx_jr)
            .tx_jr(info.tx_jr)
    })
}

/// A Notification's configuration as the discoverer keeps it: a reserved Protocol is one it
/// cannot use, so it is MIDI 1.0 (ours; the spec only calls it reserved).
pub(crate) const fn settle_protocol(config: stream::Configuration) -> stream::Configuration {
    match config.protocol {
        Field::Reserved(_) => stream::Configuration {
            protocol: Field::Value(Protocol::Midi1),
            ..config
        },
        Field::Value(_) => config,
    }
}

/// The repair of a peer's capabilities: the configuration in use is the truth on the link, so
/// the Protocols widen to `protocol` (to both, when it is not among them) and each JR
/// direction in use is supported.
fn widened(
    declared: discovery::Capabilities,
    active: stream::Configuration,
    protocol: Protocol,
) -> discovery::Capabilities {
    let protocols = if declared.protocols().contains(protocol) {
        declared.protocols()
    } else {
        discovery::Protocols::Both
    };
    discovery::Capabilities::new(protocols)
        .rx_jr(declared.receives_jr() || active.rx_jr)
        .tx_jr(declared.sends_jr() || active.tx_jr)
}

/// The Endpoint `builder` builds, for a builder whose capabilities include its Protocol and
/// the JR in use (the peer's are [`widened`]) and whose static blocks are all active.
pub(super) fn built(builder: discovery::Builder) -> discovery::Endpoint {
    builder
        .build()
        .expect("the capabilities include the Protocol and JR in use, and no block of a static discovery::Endpoint is inactive")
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
pub(crate) fn peer_endpoint(
    reader: &discovery::Reader,
    active: stream::Configuration,
) -> Option<discovery::Endpoint> {
    let info = reader.info()?;
    let count = info.function_blocks.value()?;
    // A reserved Protocol is one the link cannot use: MIDI 1.0, as `settle_protocol` reads it.
    let protocol = active.protocol.value().unwrap_or(Protocol::Midi1);
    let mut builder = discovery::Endpoint::builder(
        widened(declared_capabilities(info), active, protocol),
        protocol,
    )
    .rx_jr(active.rx_jr)
    .tx_jr(active.tx_jr);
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
    builder = builder.blocks(count, |id| {
        let read = reader.block_info(id).and_then(|held| {
            read_block(held, reader.block_name(id).copied(), peer_static).map(|(_, block)| block)
        });
        holes |= read.is_none();
        read.unwrap_or_else(placeholder)
    });
    if peer_static && !holes {
        builder = builder.static_blocks();
    }
    Some(built(builder))
}

/// The block that stands for one a peer declared and did not send or sent unreadably: it
/// is inactive, so nothing is sent to it.
fn placeholder() -> function_block::Block {
    function_block::Builder::new(
        function_block::Direction::Input,
        function_block::GroupRange::single(MidiGroup::MIN),
    )
    .active(false)
    .build()
    .expect("an input block has the unknown UI hint")
}

/// The Endpoint of a peer that is taken as a MIDI 1.0 device whatever it said: what the
/// reader heard of it (capabilities, identity and names) in the MIDI 1.0 Protocol with no
/// JR Timestamps, and the one [`inferred_block`] (MIDI 1.0 has no Function Block to
/// declare).
pub(crate) fn midi1_fallback(reader: &discovery::Reader) -> discovery::Endpoint {
    let heard = reader.info().map(declared_capabilities);
    let protocols = match heard {
        Some(heard) if heard.protocols().contains(Protocol::Midi2) => discovery::Protocols::Both,
        _ => discovery::Protocols::Midi1,
    };
    let capabilities = heard.map_or(discovery::Capabilities::new(protocols), |heard| {
        discovery::Capabilities::new(protocols)
            .rx_jr(heard.receives_jr())
            .tx_jr(heard.sends_jr())
    });
    let mut builder = discovery::Endpoint::builder(capabilities, Protocol::Midi1).static_blocks();
    if let Some(identity) = reader.identity() {
        builder = builder.identity(*identity);
    }
    if let Some(name) = reader.name() {
        builder = builder.name(*name);
    }
    if let Some(id) = reader.instance_id() {
        builder = builder.instance_id(*id);
    }
    let builder = builder.blocks(function_block::Count::ONE, |_| inferred_block());
    built(builder)
}
