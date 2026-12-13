use super::*;
use crate::midi1_device;
use crate::testing::{answers, full, id, peer as device};
use std::time::Duration;
use tutti_ump::stream::{
    BlockDirection, Capabilities, Endpoint, EndpointName, FunctionBlock, FunctionBlockCount,
    FunctionBlockInfo, GroupSpan, Midi1Port, Protocols, Stream, StreamConfig, UiHint,
};
use tutti_ump::sysex::Sysex8StreamCount;
use tutti_ump::{CiVersion, Form, Message, MidiGroup, Protocol, Ump};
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
fn learned(discovery: &EndpointDiscovery) -> &Endpoint {
    discovery.endpoint().expect("the discovery ended")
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
    peer: &mut Endpoint,
    first: Ump,
    now: Instant,
) -> (DiscoveryAction, Vec<Ump>) {
    let mut sent = vec![first];
    let mut packet = first;
    loop {
        let mut next = None;
        for reply in answers(peer, packet) {
            match connection.on_message(msg(reply), now) {
                DiscoveryAction::Send(p) => {
                    sent.push(p);
                    next = Some(p);
                }
                DiscoveryAction::Ended(e) => return (DiscoveryAction::Ended(e), sent),
                DiscoveryAction::Wait | DiscoveryAction::Changed => {}
            }
        }
        match next {
            Some(p) => packet = p,
            None => return (DiscoveryAction::Wait, sent),
        }
    }
}

/// What `peer` answers to `stream`.
fn ask(peer: &mut Endpoint, stream: Stream) -> Vec<Ump> {
    peer.respond(stream).into_iter().collect()
}

/// An Endpoint Discovery that asks for the Endpoint Info and, as set, the name and the
/// Stream Configuration.
fn discovery_asking(name: bool, configuration: bool) -> Stream {
    Stream::EndpointDiscovery {
        version: UmpVersion::V1_1,
        filter: DiscoveryFilter {
            endpoint_info: true,
            device_identity: false,
            endpoint_name: name,
            product_instance_id: false,
            stream_configuration: configuration,
        },
    }
}

fn notification(protocol: impl Into<Field<Protocol>>, rx_jr: bool, tx_jr: bool) -> Message {
    stream(Stream::StreamConfigurationNotification(StreamConfig {
        protocol: protocol.into(),
        rx_jr,
        tx_jr,
    }))
}

/// A connection to a MIDI 2.0 capable peer with no blocks, fed its Discovery
/// replies by hand, so it has sent its Stream Configuration Request.
fn requested(t0: Instant) -> EndpointDiscovery {
    let (mut c, _) = EndpointDiscovery::new(t0);
    let mut peer = Endpoint::builder(full(), Protocol::Midi1).build().unwrap();
    let replies = ask(&mut peer, discovery_asking(false, true));
    let actions: Vec<DiscoveryAction> = replies
        .into_iter()
        .map(|r| c.on_message(msg(r), t0))
        .collect();
    assert_eq!(
        actions[1],
        DiscoveryAction::Send(Ump([0xF005_0203, 0, 0, 0]))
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
    let wanted = StreamConfig {
        protocol: Field::Value(Protocol::Midi1),
        rx_jr: false,
        tx_jr: false,
    };
    let (mut c, _) = EndpointDiscovery::with_wanted(wanted, t0);
    c.on_message(
        stream(Stream::EndpointInfo(
            tutti_ump::stream::EndpointInfoNotification {
                version: UmpVersion::V1_1,
                static_function_blocks: is_static,
                function_blocks: FunctionBlockCount::new(n).unwrap().into(),
                midi2: true,
                midi1: true,
                rx_jr: false,
                tx_jr: false,
            },
        )),
        t0,
    );
    let a = c.on_message(notification(Protocol::Midi1, false, false), t0);
    assert_eq!(a, DiscoveryAction::Send(Ump([0xF010_FF03, 0, 0, 0])));
    c
}

fn info_of(n: u8) -> Message {
    stream(Stream::FunctionBlockInfo(FunctionBlockInfo {
        active: true,
        id: id(n).into(),
        direction: Field::Value(BlockDirection::Input),
        ui_hint: UiHint::Receiver,
        midi1: Field::Value(Midi1Port::No),
        first_group: MidiGroup::new(n).unwrap().into(),
        groups_spanned: GroupSpan::new(1).unwrap().into(),
        midi_ci_version: None,
        max_sysex8_streams: Sysex8StreamCount::new(0),
    }))
}

fn block_name_packet(n: u8, form: Form, text: &[u8]) -> Message {
    let mut bytes = [0u8; 13];
    bytes[..text.len()].copy_from_slice(text);
    stream(Stream::FunctionBlockName {
        block: id(n).into(),
        form,
        bytes,
    })
}

/// Block 0 of the Endpoint a connection learned when the peer, declaring `n` blocks, sent
/// `info` for it and then its (empty) name.
fn read_block(mut c: EndpointDiscovery, t0: Instant, info: Message) -> FunctionBlock {
    c.on_message(info, t0);
    let ended = c.on_message(block_name_packet(0, Form::Complete, b""), t0);
    assert_eq!(ended, DiscoveryAction::Ended(DiscoveryEnding::Negotiated));
    *learned(&c).block(id(0)).unwrap()
}

fn name_packet(form: Form, text: &[u8]) -> Message {
    let mut b = [0u8; 14];
    b[..text.len()].copy_from_slice(text);
    stream(Stream::EndpointName(form, b))
}
