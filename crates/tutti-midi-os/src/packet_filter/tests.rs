use tutti_ump::Ump;
use tutti_ump::stream::Protocol;

use super::*;

fn ump(first: u32) -> Ump {
    Ump::masked([first, 0, 0, 0])
}

const MIDI1_NOTE: u32 = 0x2090_3C64;
const MIDI2_NOTE: u32 = 0x4090_3C00;
const TIMING_CLOCK: u32 = 0x10F8_0000;
const SYSEX7: u32 = 0x3004_7E7F;
const NOOP: u32 = 0x0000_0000;
const JR_TIMESTAMP: u32 = 0x0020_0000;
const SYSEX8: u32 = 0x5001_0000;
const FLEX_DATA: u32 = 0xD010_0000;
const STREAM: u32 = 0xF000_0000;

/// A port in the MIDI 1.0 Protocol refuses Type 0x4 and takes every other type a Protocol uses: M2-104
/// section 3.2 says a MIDI 1.0 Protocol device shall not use Type 0x4, and section 3.2.1.2 lets it
/// use Utility, SysEx 8, Flex Data and UMP Stream.
#[test]
fn a_midi1_port_refuses_type_4_and_takes_the_rest() {
    let filter = PacketFilter::new(Some(Protocol::Midi1), false);
    assert_eq!(
        filter.refusal(ump(MIDI2_NOTE)),
        Some(Refusal::NotInProtocol(Protocol::Midi1))
    );
    for first in [
        MIDI1_NOTE,
        TIMING_CLOCK,
        SYSEX7,
        NOOP,
        JR_TIMESTAMP,
        SYSEX8,
        FLEX_DATA,
        STREAM,
    ] {
        assert_eq!(filter.refusal(ump(first)), None, "{first:#010x}");
    }
}

/// A port in the MIDI 2.0 Protocol refuses Type 0x2 and takes every other type a Protocol uses
/// (section 3.3.1).
#[test]
fn a_midi2_port_refuses_type_2_and_takes_the_rest() {
    let filter = PacketFilter::new(Some(Protocol::Midi2), false);
    assert_eq!(
        filter.refusal(ump(MIDI1_NOTE)),
        Some(Refusal::NotInProtocol(Protocol::Midi2))
    );
    for first in [
        MIDI2_NOTE,
        TIMING_CLOCK,
        SYSEX7,
        NOOP,
        JR_TIMESTAMP,
        SYSEX8,
        FLEX_DATA,
        STREAM,
    ] {
        assert_eq!(filter.refusal(ump(first)), None, "{first:#010x}");
    }
}

/// A port whose Protocol is not agreed refuses nothing by its Protocol.
#[test]
fn a_port_with_no_protocol_refuses_nothing() {
    let filter = PacketFilter::new(None, false);
    for first in [MIDI1_NOTE, MIDI2_NOTE, SYSEX8, FLEX_DATA, STREAM] {
        assert_eq!(filter.refusal(ump(first)), None, "{first:#010x}");
    }
}

/// A byte stream, which is MIDI 1.0, also refuses what has no bytes on it (section 6.2): Flex Data
/// passes a MIDI 1.0 Protocol UMP port and not a byte stream.
#[test]
fn a_byte_stream_refuses_what_has_no_bytes() {
    let filter = PacketFilter::new(Some(Protocol::Midi1), true);
    for first in [MIDI1_NOTE, TIMING_CLOCK, SYSEX7, NOOP] {
        assert_eq!(filter.refusal(ump(first)), None, "{first:#010x}");
    }
    for first in [JR_TIMESTAMP, SYSEX8, FLEX_DATA, STREAM] {
        assert_eq!(
            filter.refusal(ump(first)),
            Some(Refusal::NoByteStreamForm),
            "{first:#010x}"
        );
    }
    // The Protocol is asked first.
    assert_eq!(
        filter.refusal(ump(MIDI2_NOTE)),
        Some(Refusal::NotInProtocol(Protocol::Midi1))
    );
}

/// The position named is the first of the packets that is refused.
#[test]
fn the_first_packet_refused_is_named() {
    let filter = PacketFilter::new(Some(Protocol::Midi1), false);
    let packets = [
        ump(MIDI1_NOTE),
        ump(FLEX_DATA),
        ump(MIDI2_NOTE),
        ump(MIDI2_NOTE),
    ];
    assert_eq!(
        filter.first_refused(&packets),
        Some((2, Refusal::NotInProtocol(Protocol::Midi1)))
    );
    assert_eq!(filter.first_refused(&[]), None);
    assert_eq!(filter.first_refused(&packets[..2]), None);
}
