//! Turns a peer's answers to discovery requests into a [`discovery::Endpoint`].
//!
//! The `tutti-ump` [`Initiator`](discovery::Initiator) reports exactly what the peer said;
//! [`read`] adjusts answers that contradict each other so the result is always a valid Endpoint.

use tutti_ump::Group;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::Protocol;
use tutti_ump::{discovery, function_block, stream};

use super::{inferred_block, read_block};

/// Builds a [`discovery::Endpoint`] from what a peer answered to your discovery requests.
///
/// `reader` holds the peer's answers (`Initiator::heard`) and `ending` says how the exchange
/// finished.
///
/// - If the peer answered ([`Finished`](discovery::ExitStatus::Finished)), the result describes
///   it, with these adjustments so that a peer with inconsistent answers still gives a usable
///   Endpoint:
///   - a Function Block field the specification does not allow (for example a UI hint its
///     direction cannot have) is read as unknown;
///   - the blocks of a peer that declares its blocks fixed are all read as active;
///   - capabilities that leave out the Protocol or JR Timestamp direction in use are widened to
///     include it, because the connection already uses it;
///   - a block that was never sent or cannot be read becomes an inactive placeholder, and the
///     Endpoint is then no longer reported as fixed;
///   - a reserved Protocol in the configuration is taken as MIDI 1.0.
/// - If the peer did not answer ([`Unanswered`](discovery::ExitStatus::Unanswered)) or declared no
///   usable Protocol ([`NoProtocol`](discovery::ExitStatus::NoProtocol)), it is treated as a MIDI 1.0
///   device (M2-104 Appendix I): the identity and names received are kept, with the MIDI 1.0
///   Protocol, no JR Timestamps and one bidirectional Function Block on Group 1.
///
/// A `Finished` ending for which the reader never received Endpoint Info or the Stream
/// Configuration is treated like `Unanswered`.
#[must_use]
pub fn read(reader: &discovery::Reader, ending: discovery::ExitStatus) -> discovery::Endpoint {
    match ending {
        discovery::ExitStatus::Finished => negotiated(reader),
        discovery::ExitStatus::Unanswered | discovery::ExitStatus::NoProtocol => None,
    }
    .unwrap_or_else(|| midi1(reader))
}

/// The capabilities a peer's Endpoint Info declares. A peer that declares neither Protocol
/// is read as a MIDI 1.0 one: the spec gives such an Endpoint none to be in.
fn declared_capabilities(info: &stream::EndpointInfo) -> discovery::Capabilities {
    discovery::Capabilities::declared(info).unwrap_or_else(|| {
        discovery::Capabilities::builder(discovery::Protocols::Midi1)
            .receive_jr_timestamps(info.rx_jr)
            .transmit_jr_timestamps(info.tx_jr)
            .build()
    })
}

/// A Notification's configuration as the discoverer keeps it: a reserved Protocol is one it
/// cannot use, so it is MIDI 1.0 (ours; the spec only calls it reserved).
const fn settle_protocol(config: stream::Configuration) -> stream::Configuration {
    match config.protocol {
        MaybeReserved::Reserved(_) => stream::Configuration {
            protocol: MaybeReserved::Value(Protocol::Midi1),
            ..config
        },
        MaybeReserved::Value(_) => config,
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
    discovery::Capabilities::builder(protocols)
        .receive_jr_timestamps(declared.receive_jr_timestamps() || active.rx_jr)
        .transmit_jr_timestamps(declared.transmit_jr_timestamps() || active.tx_jr)
        .build()
}

/// The Endpoint `builder` builds, for a builder whose capabilities include its Protocol and
/// the JR in use (the peer's are [`widened`]) and whose static blocks are all active.
pub(super) fn built(builder: discovery::Builder) -> discovery::Endpoint {
    builder
        .build()
        .expect("the capabilities include the Protocol and JR in use, and no block of a static discovery::Endpoint is inactive")
}

/// The Endpoint a negotiated peer declared, as `reader` heard it, in the configuration it
/// last notified (settled by [`settle_protocol`]); `None` until Endpoint Info and the
/// configuration are heard.
fn negotiated(reader: &discovery::Reader) -> Option<discovery::Endpoint> {
    let info = reader.info()?;
    let active = settle_protocol(reader.configuration()?);
    let count = info.number_of_function_blocks.value()?;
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
    if let Some(id) = reader.product_instance_id() {
        builder = builder.product_instance_id(*id);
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
        builder = builder.static_function_blocks();
    }
    Some(built(builder))
}

/// The block that stands for one a peer declared and did not send or sent unreadably: it
/// is inactive, so nothing is sent to it.
fn placeholder() -> function_block::Block {
    function_block::Builder::new(
        function_block::Direction::Input,
        function_block::GroupRange::single(Group::MIN),
    )
    .active(false)
    .build()
    .expect("an input block has the unknown UI hint")
}

/// The Endpoint of a peer taken as a MIDI 1.0 device whatever it said: what the reader heard of
/// it (capabilities, identity and names) in the MIDI 1.0 Protocol with no JR Timestamps, and the
/// one [`inferred_block`] (MIDI 1.0 has no Function Block to declare).
fn midi1(reader: &discovery::Reader) -> discovery::Endpoint {
    let heard = reader.info().map(declared_capabilities);
    let protocols = match heard {
        Some(heard) if heard.protocols().contains(Protocol::Midi2) => discovery::Protocols::Both,
        _ => discovery::Protocols::Midi1,
    };
    let capabilities = heard.map_or(discovery::Capabilities::new(protocols), |heard| {
        discovery::Capabilities::builder(protocols)
            .receive_jr_timestamps(heard.receive_jr_timestamps())
            .transmit_jr_timestamps(heard.transmit_jr_timestamps())
            .build()
    });
    let mut builder =
        discovery::Endpoint::builder(capabilities, Protocol::Midi1).static_function_blocks();
    if let Some(identity) = reader.identity() {
        builder = builder.identity(*identity);
    }
    if let Some(name) = reader.name() {
        builder = builder.name(*name);
    }
    if let Some(id) = reader.product_instance_id() {
        builder = builder.product_instance_id(*id);
    }
    let builder = builder.blocks(function_block::Count::ONE, |_| inferred_block());
    built(builder)
}

#[cfg(test)]
mod tests;
