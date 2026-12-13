use web_time::Instant;

use tutti_ump::{MidiChannel, MidiGroup, Protocol};

use tutti_ump::stream::{
    BlockDirection, Capabilities, FunctionBlock, FunctionBlockId, Midi1Bandwidth, Midi1Port,
    Protocols,
};

use super::*;
use crate::testing::{full, groups};
use tutti_midi_ci::Initiator;
use tutti_midi_ci::{
    CiMessage, Decoded, Muid, ProfileChannels, ProfileFormat, ProfileInitiator, ProfileTarget,
};
use tutti_midi_profiles::{ProfileSpec, ProfileZone};

const OURS: u32 = 0x0100_0001;
const PEER: u32 = 0x0200_0002;

fn ch(n: u8) -> MidiChannel {
    MidiChannel::new(n).unwrap()
}

fn block_id() -> FunctionBlockId {
    FunctionBlockId::new(0).unwrap()
}

/// A MIDI 1.0 and 2.0 Endpoint in `protocol`, JR off, with block 0 over Group 1.
fn endpoint(protocol: Protocol, direction: BlockDirection, active: bool) -> Endpoint {
    Endpoint::builder(Capabilities::new(Protocols::Both), protocol)
        .block(FunctionBlock::new(direction, groups(0, 1)).active(active))
        .unwrap()
        .build()
        .unwrap()
}

/// An Endpoint in `protocol` with block 0 as `port`, JR receiving `rx_jr`.
fn endpoint_with(protocol: Protocol, port: Midi1Port, rx_jr: bool) -> Endpoint {
    let block = match port {
        Midi1Port::Unrestricted => FunctionBlock::midi1_port(
            BlockDirection::Bidirectional,
            MidiGroup::MIN,
            Midi1Bandwidth::Unrestricted,
        ),
        Midi1Port::Restricted => FunctionBlock::midi1_port(
            BlockDirection::Bidirectional,
            MidiGroup::MIN,
            Midi1Bandwidth::Restricted,
        ),
        _ => FunctionBlock::new(BlockDirection::Bidirectional, groups(0, 1)),
    };
    Endpoint::builder(full(), protocol)
        .receiving_jr(rx_jr)
        .block(block)
        .unwrap()
        .build()
        .unwrap()
}

#[test]
fn a_restricted_midi_1_port_is_a_restricted_midi_1_voice() {
    // M2-104 §7.1.8: the MIDI 1.0 field is 0x00 no, 0x01 yes, 0x02 yes with the
    // bandwidth restricted to 31.25 kb/s.
    for (port, rate) in [
        (Midi1Port::Restricted, Midi1Rate::Restricted),
        (Midi1Port::Unrestricted, Midi1Rate::Unrestricted),
        (Midi1Port::No, Midi1Rate::Unrestricted),
    ] {
        let endpoint = endpoint_with(Protocol::Midi1, port, false);
        assert_eq!(
            of(&endpoint, &table(&[])).unwrap().voice(),
            ChannelVoice::Midi1 { rate },
            "{port:?}"
        );
    }
    // The restriction is a MIDI 1.0 one: MIDI 2.0 messages carry none.
    let endpoint = endpoint_with(Protocol::Midi2, Midi1Port::Restricted, false);
    assert_eq!(
        of(&endpoint, &table(&[])).unwrap().voice(),
        ChannelVoice::Midi2
    );
}

#[test]
fn jr_timestamps_are_prepended_when_the_endpoint_receives_them() {
    // M2-104 §7.1.6.1: the Stream Configuration has a receive and a transmit
    // direction; what the sender sends is the Endpoint's receive.
    for (rx_jr, expected) in [(true, JrTimestamps::Prepended), (false, JrTimestamps::Off)] {
        let endpoint = endpoint_with(Protocol::Midi2, Midi1Port::No, rx_jr);
        assert_eq!(
            of(&endpoint, &table(&[])).unwrap().jr_timestamps(),
            expected
        );
    }
    let endpoint = Endpoint::builder(full(), Protocol::Midi2)
        .sending_jr(true)
        .block(FunctionBlock::new(
            BlockDirection::Bidirectional,
            groups(0, 1),
        ))
        .unwrap()
        .build()
        .unwrap();
    assert_eq!(
        of(&endpoint, &table(&[])).unwrap().jr_timestamps(),
        JrTimestamps::Off,
        "the Endpoint's own timestamps are not ours to send"
    );
}

fn speaking(protocol: Protocol) -> Endpoint {
    endpoint(protocol, BlockDirection::Bidirectional, true)
}

/// The target at `address`; only a Channel names a count (§7.10 note).
fn target(address: CiDeviceId, channels: u16) -> ProfileTarget {
    match address {
        CiDeviceId::Channel(channel) => ProfileTarget::Channel {
            channel,
            channels: ProfileChannels::new(channels).unwrap(),
        },
        CiDeviceId::Group => ProfileTarget::Group,
        CiDeviceId::FunctionBlock => ProfileTarget::FunctionBlock,
    }
}

/// The table of a peer that reported each `(address, channels)` as an enabled
/// MPE Profile, in a version 2 report, or in a version 1 one for `None`.
fn table(reports: &[(CiDeviceId, Option<u16>)]) -> ProfileTable {
    let mut peer = ProfileInitiator::new(
        Muid::new(OURS).unwrap(),
        Muid::new(PEER).unwrap(),
        Instant::now(),
        &mut Vec::new(),
    );
    for &(address, channels) in reports {
        peer.on_message(
            &Decoded::Message(CiMessage::ProfileEnabled {
                source: Muid::new(PEER).unwrap(),
                format: match channels {
                    Some(channels) => ProfileFormat::current(target(address, channels)),
                    None => ProfileFormat::Version1 { address },
                },
                profile: ProfileZone::PROFILE,
            }),
            Instant::now(),
            &mut Vec::new(),
        );
    }
    peer.table().clone()
}

fn channel(n: u8) -> CiDeviceId {
    CiDeviceId::Channel(ch(n))
}

fn of(endpoint: &Endpoint, table: &ProfileTable) -> Result<Dialect, DialectError> {
    Dialect::of(endpoint, block_id(), table)
}

#[test]
fn the_active_protocol_is_the_channel_voice_to_send() {
    // M2-104 §7.1.6.2: the Protocol of the active stream configuration.
    let none = table(&[]);
    assert_eq!(
        of(&speaking(Protocol::Midi1), &none).unwrap().voice(),
        ChannelVoice::Midi1 {
            rate: Midi1Rate::Unrestricted
        }
    );
    assert_eq!(
        of(&speaking(Protocol::Midi2), &none).unwrap().voice(),
        ChannelVoice::Midi2
    );
}

#[test]
fn a_block_without_a_profile_is_channelized() {
    assert_eq!(
        *of(&speaking(Protocol::Midi2), &table(&[]))
            .unwrap()
            .expression(),
        Expression::Channelized
    );
}

/// Spec: m2-104/7.1.8#4
#[test]
fn a_block_that_is_unknown_inactive_or_transmit_only_is_no_dialect() {
    // M2-104 §7.1.8: the Active flag and the BlockDirection of a Function Block.
    let none = table(&[]);
    let other = FunctionBlockId::new(5).unwrap();
    assert_eq!(
        Dialect::of(&speaking(Protocol::Midi2), other, &none),
        Err(DialectError::UnknownBlock(other))
    );
    assert_eq!(
        of(
            &endpoint(Protocol::Midi2, BlockDirection::Bidirectional, false),
            &none
        ),
        Err(DialectError::Inactive(block_id()))
    );
    assert_eq!(
        of(
            &endpoint(Protocol::Midi2, BlockDirection::Output, true),
            &none
        ),
        Err(DialectError::NotReceiving(block_id()))
    );
    assert!(
        of(
            &endpoint(Protocol::Midi2, BlockDirection::Input, true),
            &none
        )
        .is_ok()
    );
}

mod mpe;
