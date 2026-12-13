use super::*;
use crate::midi1_device;
use crate::testing::{answers, full, id, peer as device};
use std::time::Duration;
use tutti_ump::function_block::CiVersion;
use tutti_ump::stream::Protocol;
use tutti_ump::stream::{EndpointName, Stream};
use tutti_ump::sysex7::Form;
use tutti_ump::sysex8::MaxStreams;
use tutti_ump::{Message, MidiGroup, Ump};
use tutti_ump::{discovery, function_block, stream};
use tutti_units::Losses;
use web_time::Instant;

mod blocks;
mod follow;
mod negotiation;
mod retry;

fn at(base: Instant, ms: u64) -> Instant {
    base + Duration::from_millis(ms)
}

fn msg(u: Ump) -> Message {
    u.decode().unwrap()
}

fn stream(s: Stream) -> Message {
    Message::Stream(s)
}

/// The Endpoint a discovery that has ended learned.
fn learned(discovery: &EndpointDiscovery) -> &discovery::Endpoint {
    discovery.endpoint().expect("the discovery ended")
}

/// A new discovery and the Endpoint Discovery it says to send.
fn begin(now: Instant) -> (EndpointDiscovery, DiscoveryAction) {
    let mut out = Vec::new();
    let discovery = EndpointDiscovery::new(now, &mut out);
    (discovery, only(out))
}

/// As [`begin`], for a discovery that asks for `wanted`.
fn begin_wanted(
    wanted: stream::Configuration,
    now: Instant,
) -> (EndpointDiscovery, DiscoveryAction) {
    let mut out = Vec::new();
    let discovery = EndpointDiscovery::with_wanted(wanted, now, &mut out);
    (discovery, only(out))
}

fn only(mut out: Vec<DiscoveryAction>) -> DiscoveryAction {
    assert_eq!(out.len(), 1, "one action: {out:?}");
    out.remove(0)
}

/// The one action a discovery takes on a call, or `None` when it takes none.
trait Drive {
    fn heard(&mut self, message: Message, now: Instant) -> Option<DiscoveryAction>;
    fn elapsed(&mut self, now: Instant) -> Option<DiscoveryAction>;
}

impl Drive for EndpointDiscovery {
    fn heard(&mut self, message: Message, now: Instant) -> Option<DiscoveryAction> {
        let mut out = Vec::new();
        self.on_message(message, now, &mut out);
        assert!(out.len() <= 1, "one action a call, got {out:?}");
        out.pop()
    }

    fn elapsed(&mut self, now: Instant) -> Option<DiscoveryAction> {
        let mut out = Vec::new();
        self.on_timeout(now, &mut out);
        assert!(out.len() <= 1, "one action a call, got {out:?}");
        out.pop()
    }
}

/// The Endpoint Discovery a new connection says to send.
fn discovery_of(first: DiscoveryAction) -> Ump {
    let DiscoveryAction::Send(discovery) = first else {
        panic!("a new connection sends its Discovery first, not {first:?}")
    };
    discovery
}

/// What a connection sent, answered by `peer` until it stops sending.
fn run(
    connection: &mut EndpointDiscovery,
    peer: &mut discovery::Endpoint,
    first: Ump,
    now: Instant,
) -> (Option<DiscoveryAction>, Vec<Ump>) {
    let mut sent = vec![first];
    let mut packet = first;
    loop {
        let mut next = None;
        for reply in answers(peer, packet) {
            match connection.heard(msg(reply), now) {
                Some(DiscoveryAction::Send(p)) => {
                    sent.push(p);
                    next = Some(p);
                }
                Some(DiscoveryAction::Ended(e)) => return (Some(DiscoveryAction::Ended(e)), sent),
                Some(DiscoveryAction::Changed) | None => {}
            }
        }
        match next {
            Some(p) => packet = p,
            None => return (None, sent),
        }
    }
}

/// What `peer` answers to `stream`.
fn ask(peer: &mut discovery::Endpoint, stream: Stream) -> Vec<Ump> {
    peer.respond(stream).into_iter().flatten().collect()
}

/// An Endpoint Discovery that asks for the Endpoint Info and, as set, the name and the
/// Stream Configuration.
fn discovery_asking(name: bool, configuration: bool) -> Stream {
    Stream::EndpointDiscovery(stream::EndpointDiscovery {
        version: UmpVersion::V1_1,
        filter: DiscoveryFilter {
            endpoint_info: true,
            device_identity: false,
            endpoint_name: name,
            product_instance_id: false,
            stream_configuration: configuration,
        },
    })
}

fn notification(protocol: impl Into<Field<Protocol>>, rx_jr: bool, tx_jr: bool) -> Message {
    stream(Stream::StreamConfigurationNotification(
        stream::Configuration {
            protocol: protocol.into(),
            rx_jr,
            tx_jr,
        },
    ))
}

/// A connection to a MIDI 2.0 capable peer with no blocks, fed its Discovery
/// replies by hand, so it has sent its Stream Configuration Request.
fn requested(t0: Instant) -> EndpointDiscovery {
    let (mut c, _) = begin(t0);
    let mut peer = discovery::Endpoint::builder(full(), Protocol::Midi1)
        .build()
        .unwrap();
    let replies = ask(&mut peer, discovery_asking(false, true));
    let actions: Vec<Option<DiscoveryAction>> =
        replies.into_iter().map(|r| c.heard(msg(r), t0)).collect();
    assert_eq!(
        actions[1],
        Some(DiscoveryAction::Send(Ump::masked([0xF005_0203, 0, 0, 0])))
    );
    c
}

/// A connection that wants MIDI 1.0 from a peer that declares `n` blocks and
/// is in MIDI 1.0: it has gone straight to Function Block discovery.
fn in_blocks(t0: Instant, n: u8) -> EndpointDiscovery {
    in_blocks_declaring(t0, n, true)
}

/// As [`in_blocks`], for a peer that declares its blocks static or not.
fn in_blocks_declaring(t0: Instant, n: u8, is_static: bool) -> EndpointDiscovery {
    let wanted = stream::Configuration {
        protocol: Field::Value(Protocol::Midi1),
        rx_jr: false,
        tx_jr: false,
    };
    let (mut c, _) = begin_wanted(wanted, t0);
    c.heard(
        stream(Stream::EndpointInfo(tutti_ump::stream::EndpointInfo {
            version: UmpVersion::V1_1,
            static_function_blocks: is_static,
            function_blocks: function_block::Count::new(n).unwrap().into(),
            protocols: Some(discovery::Protocols::Both),
            rx_jr: false,
            tx_jr: false,
        })),
        t0,
    );
    let a = c.heard(notification(Protocol::Midi1, false, false), t0);
    assert_eq!(
        a,
        Some(DiscoveryAction::Send(Ump::masked([0xF010_FF03, 0, 0, 0])))
    );
    c
}

fn info_of(n: u8) -> Message {
    stream(Stream::FunctionBlockInfo(function_block::Info {
        active: true,
        id: id(n).into(),
        direction: Field::Value(function_block::Direction::Input),
        ui_hint: function_block::UiHint::Receiver,
        midi1: None,
        first_group: MidiGroup::new(n).unwrap().into(),
        groups_spanned: function_block::GroupSpan::new(1).unwrap().into(),
        midi_ci_version: None,
        max_sysex8_streams: MaxStreams::new(0),
    }))
}

fn block_name_packet(n: u8, form: Form, text: &[u8]) -> Message {
    let mut bytes = [0u8; 13];
    bytes[..text.len()].copy_from_slice(text);
    stream(Stream::FunctionBlockName(stream::BlockNameChunk {
        block: id(n).into(),
        form,
        bytes,
    }))
}

/// Block 0 of the Endpoint a connection learned when the peer, declaring `n` blocks, sent
/// `info` for it and then its (empty) name.
fn read_block(mut c: EndpointDiscovery, t0: Instant, info: Message) -> function_block::Block {
    c.heard(info, t0);
    let ended = c.heard(block_name_packet(0, Form::Complete, b""), t0);
    assert_eq!(
        ended,
        Some(DiscoveryAction::Ended(DiscoveryEnding::Negotiated))
    );
    *learned(&c).block(id(0)).unwrap()
}

fn name_packet(form: Form, text: &[u8]) -> Message {
    let mut b = [0u8; 14];
    b[..text.len()].copy_from_slice(text);
    stream(Stream::EndpointName(stream::Chunk { form, bytes: b }))
}
