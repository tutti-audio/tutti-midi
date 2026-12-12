//! The Stream IDs of a System Exclusive 8 sender (M2-104 section 7.8, "Stream id", and section
//! 7.8.1's abort): which IDs are free, which are owed an abort, and what the packets of a message
//! write.

use tutti_midi_protocol::{Sysex8Packets, Sysex8StreamIds};
use tutti_ump::sysex::Sysex8StreamCount;
use tutti_ump::{MidiGroup, Ump};

const G0: MidiGroup = MidiGroup::new(0).unwrap();

/// The Stream ID in the first word of a packet (Figure 85, byte 3).
fn wire_id(ump: Ump) -> u8 {
    ((ump.0[0] >> 8) & 0xFF) as u8
}

/// The first packet of `payload` on a freshly opened stream of `ids`, the
/// message left open.
fn start<'a>(
    ids: &'a Sysex8StreamIds,
    payload: &'a [u8],
) -> Option<(Ump, Sysex8Packets<'a>)> {
    let mut packets = ids.open()?.packets(G0, payload);
    Some((packets.next().unwrap(), packets))
}

/// Section 7.8, Stream id: a device with only one stream uses Stream ID 0,
/// whether it declared one stream or has not been discovered.
/// Spec: m2-104/7.8#5
#[test]
fn a_one_stream_device_uses_stream_id_0() {
    for ids in [
        Sysex8StreamIds::undiscovered(),
        Sysex8StreamIds::discovered(Sysex8StreamCount::new(1)),
    ] {
        assert_eq!(ids.count(), Sysex8StreamCount::new(1));
        for ump in ids.open().unwrap().packets(G0, &[0x80; 40]) {
            assert_eq!(wire_id(ump), 0);
        }
    }
}

/// Section 7.8, Stream id: without discovery of multi-stream support only one
/// stream is sent at a time: a second is refused while the first message is
/// open, never interleaved, and is available once the first is written.
/// Spec: m2-104/7.8#6
#[test]
fn without_discovery_a_second_concurrent_stream_is_refused() {
    let ids = Sysex8StreamIds::undiscovered();
    let (_, first) = start(&ids, &[0x80; 40]).unwrap();
    assert!(ids.open().is_none());
    drop(first.collect::<Vec<_>>());
    assert_eq!(wire_id(start(&ids, &[1]).unwrap().0), 0);
}

/// Section 7.8, Stream id: a receiver of N streams takes Stream IDs 0 to N-1
/// only, and a stream beyond N waits until a message is written.
/// Spec: m2-104/7.8#7
#[test]
fn n_streams_use_only_stream_ids_0_to_n_minus_1() {
    let ids = Sysex8StreamIds::discovered(Sysex8StreamCount::new(3));
    let open: Vec<_> = (0..3).map(|_| start(&ids, &[0x80; 40]).unwrap()).collect();
    assert_eq!(
        open.iter().map(|(u, _)| wire_id(*u)).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert!(ids.open().is_none(), "a fourth waits");
    let mut open = open;
    let (_, middle) = open.remove(1);
    drop(middle.collect::<Vec<_>>());
    assert_eq!(wire_id(start(&ids, &[1]).unwrap().0), 1);
    let all = Sysex8StreamIds::discovered(Sysex8StreamCount::new(255));
    let streams: Vec<_> = std::iter::from_fn(|| all.open()).collect();
    assert_eq!(streams.len(), 255);
}

/// Function Block Info: `Max Number of SysEx 8 Streams` 0 is a receiver that
/// takes no System Exclusive 8, so it hands out no stream.
#[test]
fn a_receiver_declaring_zero_streams_gets_none() {
    assert!(
        Sysex8StreamIds::discovered(Sysex8StreamCount::new(0))
            .open()
            .is_none()
    );
}

/// Section 7.8.1: the abort is an End with `# of bytes` 0xF and zero data on
/// the message's Stream ID, and it frees the ID.
/// Spec: m2-104/7.8.1#1
#[test]
fn an_abort_ends_the_message_and_frees_its_id() {
    let ids = Sysex8StreamIds::discovered(Sysex8StreamCount::new(2));
    let (_, _held) = start(&ids, &[0x80; 40]).unwrap();
    let (_, packets) = start(&ids, &[0x80; 40]).unwrap();
    assert_eq!(packets.abort(), Ump([0x503F_0100, 0, 0, 0]));
    assert_eq!(wire_id(start(&ids, &[1]).unwrap().0), 1);
}

/// Section 7.8.1: a message dropped part-way is open on the receiver, so its
/// Stream ID is not reopened; the abort it owes (an End with `# of bytes` 0xF
/// on the message's Group) is taken, and the ID is free again.
/// Spec: m2-104/7.8.1#1
#[test]
fn an_unfinished_message_keeps_its_id_until_its_abort_is_taken() {
    let ids = Sysex8StreamIds::discovered(Sysex8StreamCount::new(2));
    let g5 = MidiGroup::new(5).unwrap();
    let mut packets = ids.open().unwrap().packets(g5, &[0x80; 40]);
    packets.next().unwrap();
    drop(packets);
    // ID 0 is owed an abort: the next open is ID 1.
    assert_eq!(wire_id(start(&ids, &[1]).unwrap().0), 1);
    assert_eq!(ids.take_abort(), Some(Ump([0x553F_0000, 0, 0, 0])));
    assert_eq!(ids.take_abort(), None);
    assert_eq!(wire_id(start(&ids, &[1]).unwrap().0), 0);
}

/// An opened stream dropped without writing frees its ID: nothing was sent.
#[test]
fn an_unused_stream_frees_its_id() {
    let ids = Sysex8StreamIds::undiscovered();
    drop(ids.open().unwrap());
    assert_eq!(wire_id(start(&ids, &[1]).unwrap().0), 0);
    drop(ids.open().unwrap().packets(G0, &[1]));
    assert!(ids.open().is_some());
}

/// Section 7.8.1: a sender out of data ends the message with an End of zero
/// data and `# of bytes` 0x1 (the data so far is valid) or 0xF (incomplete or
/// unknown); either frees the ID.
/// Spec: m2-104/7.8.1#1
#[test]
fn an_early_end_is_an_end_of_one_or_f_bytes_and_frees_the_id() {
    let ids = Sysex8StreamIds::undiscovered();
    let (_, packets) = start(&ids, &[0x80; 40]).unwrap();
    assert_eq!(packets.end_early(), Ump([0x5031_0000, 0, 0, 0]));
    let (_, packets) = start(&ids, &[0x80; 40]).unwrap();
    assert_eq!(packets.abort(), Ump([0x503F_0000, 0, 0, 0]));
    assert!(ids.open().is_some());
}
