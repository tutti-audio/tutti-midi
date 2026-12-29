//! Sending: what this crate writes reaches the peer, now or by the kernel's queue.

use std::sync::mpsc::TrySendError;
use std::time::Duration;

use tutti_alsa::MidiVersion;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_ump::{Instant, Ump};
use tutti_midi_os::{Error, Output};

use crate::support::{
    Device, Rig, midi1_note_off, midi1_note_on, midi2_note_on, next_ump, sink, umps_in_the_queue,
};

/// A peer that can be written to, and an output to it.
fn rig_with_output(tag: &str) -> (Rig, Device, Output) {
    let rig = Rig::open(tag);
    let device = Device::ump(tag, MidiVersion::Midi1, sink());
    let output = rig
        .client
        .open_output(&rig.listed(&device.listed_as()))
        .expect("an output");
    (rig, device, output)
}

/// A packet sent arrives at the peer as sent.
#[test]
fn send_reaches_the_peer() {
    let _slot = crate::support::slot();
    let (_rig, device, output) = rig_with_output("send");
    assert_eq!(output.protocol(), Some(Protocol::Midi1));
    output
        .send(&[midi1_note_on(), midi1_note_off()])
        .expect("a send");
    assert_eq!(next_ump(&device.client), midi1_note_on());
    assert_eq!(next_ump(&device.client), midi1_note_off());
    assert_eq!(
        output.scheduled(),
        0,
        "the kernel's queue holds timed packets"
    );
}

/// An empty send does nothing.
#[test]
fn sending_nothing_sends_nothing() {
    let _slot = crate::support::slot();
    let (_rig, device, output) = rig_with_output("empty");
    output.send(&[]).expect("an empty send");
    output.send(&[midi1_note_on()]).expect("a send");
    assert_eq!(
        umps_in_the_queue(&device.client),
        [midi1_note_on()].as_slice()
    );
}

/// `send_at` delivers by the kernel's queue: the packet for the earlier time arrives first,
/// whatever order the calls came in, and a time already past sends now. No time is asserted.
#[test]
fn send_at_delivers_in_the_order_of_the_times() {
    let _slot = crate::support::slot();
    let (rig, device, output) = rig_with_output("sendat");
    let now = rig.client.now();
    output
        .send_at(now + Duration::from_millis(80), &[midi1_note_off()])
        .expect("a later send");
    output
        .send_at(now + Duration::from_millis(20), &[midi1_note_on()])
        .expect("an earlier send");
    assert_eq!(next_ump(&device.client), midi1_note_on());
    assert_eq!(next_ump(&device.client), midi1_note_off());
    // A time of the origin is long past.
    output
        .send_at(Instant::from_micros(0), &[midi1_note_on()])
        .expect("a send in the past");
    assert_eq!(next_ump(&device.client), midi1_note_on());
    assert_eq!(output.scheduled(), 0);
}

/// Six packets for one time, each in a call of its own, arrive in the order of the calls. Twenty
/// rounds, as one that is not ordered may come out right by chance.
#[test]
fn what_separate_calls_schedule_for_one_time_arrives_in_their_order() {
    let _slot = crate::support::slot();
    let (rig, device, output) = rig_with_output("onetime");
    // Note On of six keys, channel 1.
    let notes: [Ump; 6] =
        [60, 61, 62, 63, 64, 65].map(|key| Ump::masked([0x2090_0040 | key << 8, 0, 0, 0]));
    for _ in 0..20 {
        let at = rig.client.now() + Duration::from_millis(20);
        for note in notes {
            output.send_at(at, &[note]).expect("scheduled");
        }
        assert_eq!(notes.map(|_| next_ump(&device.client)), notes);
    }
}

/// A MIDI 2.0 packet to a MIDI 1.0 port is refused by name, with its position, and nothing is
/// sent, not even the packets before it.
#[test]
fn a_midi2_packet_to_a_midi1_port_is_not_in_the_protocol() {
    let _slot = crate::support::slot();
    let (_rig, device, output) = rig_with_output("form");
    let refused = output.send(&[midi1_note_on(), midi2_note_on()]);
    assert!(matches!(
        refused,
        Err(Error::NotInProtocol {
            index: 1,
            protocol: Protocol::Midi1
        })
    ));
    output.send(&[midi1_note_off()]).expect("a send");
    assert_eq!(
        next_ump(&device.client),
        midi1_note_off(),
        "the first call sent nothing"
    );
}

/// Flex Data (Type 0xD) is a message type a MIDI 1.0 Protocol port may use (M2-104 section
/// 3.2.1.2), so it is sent, not refused.
#[test]
fn a_flex_data_packet_goes_to_a_midi1_port() {
    let _slot = crate::support::slot();
    let (_rig, device, output) = rig_with_output("flex");
    // Set Tempo (Flex Data status 0x00, bank 0x00 in the Setup and Performance addresses).
    let flex = Ump::masked([0xD010_0000, 0x02FA_F080, 0, 0]);
    output.send(&[flex]).expect("a send");
    assert_eq!(next_ump(&device.client), flex);
}

/// For `send_at` the packet the Protocol does not use is counted refused at the call, and the rest
/// is scheduled.
#[test]
fn send_at_counts_a_packet_not_in_the_protocol_refused() {
    let _slot = crate::support::slot();
    let (rig, device, output) = rig_with_output("formtimed");
    output
        .send_at(rig.client.now(), &[midi2_note_on(), midi1_note_on()])
        .expect("the call is accepted");
    assert_eq!(output.unsent().refused, 1);
    assert_eq!(next_ump(&device.client), midi1_note_on());
}

/// How many single packets a fresh destination takes before it has no room: what the sequencer
/// gives a client that does not read. The call that finds none returns `WouldBlock` with none
/// taken.
fn room(rig: &Rig, tag: &str) -> usize {
    let (_, _device, output) = {
        let device = Device::ump(tag, MidiVersion::Midi1, sink());
        let output = rig
            .client
            .open_output(&rig.listed(&device.listed_as()))
            .expect("an output");
        ((), device, output)
    };
    let mut sent = 0_usize;
    loop {
        match output.send(&[midi1_note_on()]) {
            Ok(()) => sent += 1,
            Err(Error::WouldBlock { taken: 0 }) => return sent,
            Err(other) => panic!("unexpected {other}"),
        }
        assert!(sent < 1_000_000, "the destination never filled");
    }
}

/// A destination with no room takes a prefix and says how many: a batch to a destination that has
/// room for `pool` packets takes `pool`, as one packet at a time does.
#[test]
fn a_full_destination_returns_would_block_with_the_packets_taken() {
    let _slot = crate::support::slot();
    let rig = Rig::open("full");
    let pool = room(&rig, "measure");
    assert!(pool > 0, "a destination has some room");

    let device = Device::ump("batch", MidiVersion::Midi1, sink());
    let output = rig
        .client
        .open_output(&rig.listed(&device.listed_as()))
        .expect("an output");
    let batch = vec![midi1_note_on(); 3 * pool];
    assert!(matches!(
        output.send(&batch),
        Err(Error::WouldBlock { taken }) if taken == pool
    ));
    assert_eq!(output.unsent().lost, 0, "no message was cut");
    // The destination is full, so the next call takes none.
    assert!(matches!(
        output.send(&batch[..4]),
        Err(Error::WouldBlock { taken: 0 })
    ));
}

/// A message of several packets that the destination fills inside is cut: it is taken whole, its
/// head is sent, and its tail is counted lost, so the caller never resends half of it.
#[test]
fn a_message_the_destination_fills_inside_is_cut_and_its_tail_counted() {
    let _slot = crate::support::slot();
    let rig = Rig::open("cut");
    let pool = room(&rig, "measure");
    let device = Device::ump("cut", MidiVersion::Midi1, sink());
    let output = rig
        .client
        .open_output(&rig.listed(&device.listed_as()))
        .expect("an output");
    // SysEx7 (M2-104 section 7.7): a Start, a Continue and an End packet of one message.
    let message = [
        Ump::masked([0x3016_0102, 0x0304_0506, 0, 0]),
        Ump::masked([0x3026_0708, 0x090A_0B0C, 0, 0]),
        Ump::masked([0x3033_0D0E, 0x0F00_0000, 0, 0]),
    ];
    let batch: Vec<Ump> = message
        .iter()
        .copied()
        .cycle()
        .take(3 * (pool + 3))
        .collect();
    // The destination has room for `pool` packets: the message that holds the `pool`th is cut there.
    let cut = pool % 3;
    let expected_lost = if cut == 0 { 0 } else { 3 - cut };
    assert!(matches!(
        output.send(&batch),
        Err(Error::WouldBlock { taken }) if taken == pool + expected_lost
    ));
    assert_eq!(output.unsent().lost, expected_lost as u64);
}

/// A message cut at the end of the call leaves nothing for the caller to resend: the call took
/// every packet, so it is `Ok`, and the tail the destination had no room for is counted lost.
#[test]
fn a_cut_final_message_is_taken_and_its_tail_counted() {
    let _slot = crate::support::slot();
    let rig = Rig::open("cutlast");
    let pool = room(&rig, "measure");
    let device = Device::ump("cutlast", MidiVersion::Midi1, sink());
    let output = rig
        .client
        .open_output(&rig.listed(&device.listed_as()))
        .expect("an output");
    // SysEx7 (M2-104 section 7.7): a Start, a Continue and an End packet of one message.
    let message = [
        Ump::masked([0x3016_0102, 0x0304_0506, 0, 0]),
        Ump::masked([0x3026_0708, 0x090A_0B0C, 0, 0]),
        Ump::masked([0x3033_0D0E, 0x0F00_0000, 0, 0]),
    ];
    // Single packets, then whole messages, then one message that has room for its first packet
    // only: it is the last of the call.
    let singles = (pool + 3 - 1) % 3;
    let wholes = (pool - singles - 1) / 3;
    let mut batch = vec![midi1_note_on(); singles];
    for _ in 0..=wholes {
        batch.extend_from_slice(&message);
    }
    assert_eq!(batch.len(), pool + 2);
    assert!(
        output.send(&batch).is_ok(),
        "the call took every packet, the last one cut"
    );
    assert_eq!(output.unsent().lost, 2, "the tail of the cut message");
}

/// A `send_at` the output pool cannot hold whole is refused with the packets returned, and none of
/// them is scheduled.
#[test]
fn send_at_over_the_pool_is_full_with_the_packets_returned() {
    let _slot = crate::support::slot();
    let (rig, device, output) = rig_with_output("pool");
    let packets = vec![midi1_note_on(); 100_000];
    let Err(TrySendError::Full(returned)) = output.send_at(rig.client.now(), &packets) else {
        panic!("the pool holds no 100000 packets");
    };
    assert_eq!(returned, packets);
    assert_eq!(output.scheduled(), 0);
    // Nothing of the refused call was scheduled: the first thing the peer reads is the marker.
    output
        .send_at(rig.client.now(), &[midi1_note_off()])
        .expect("a send");
    assert_eq!(next_ump(&device.client), midi1_note_off());
}

/// A closed client closes its outputs: `send` is `Closed`, and `send_at` is `Disconnected` with
/// the packets returned.
#[test]
fn a_closed_output_refuses_by_name() {
    let _slot = crate::support::slot();
    let (rig, _device, output) = rig_with_output("closed");
    rig.client.close();
    assert!(output.is_closed());
    assert!(matches!(
        output.send(&[midi1_note_on()]),
        Err(Error::Closed)
    ));
    let packets = [midi1_note_on()];
    assert!(matches!(
        output.send_at(Instant::from_micros(0), &packets),
        Err(TrySendError::Disconnected(returned)) if returned == packets
    ));
}

/// An output whose port vanishes ends, naming the port.
#[test]
fn an_output_whose_port_vanishes_ends() {
    let _slot = crate::support::slot();
    let (rig, device, output) = rig_with_output("vanish");
    let handle = output.port();
    drop(device);
    rig.wait_until(|| output.is_closed());
    assert!(matches!(output.error(), Some(Error::NotFound(h)) if h == handle));
}

/// `close` is graceful: it waits for the queue to deliver what `send_at` scheduled, so the peer
/// has it when `close` returns. Nothing is asserted of how long that took.
#[test]
fn close_delivers_what_was_scheduled() {
    let _slot = crate::support::slot();
    let (rig, device, output) = rig_with_output("closing");
    let at = rig.client.now() + Duration::from_millis(150);
    output
        .send_at(at, &[midi1_note_on(), midi1_note_off()])
        .expect("a scheduled send");
    output.close().expect("a close that waited");
    assert_eq!(
        umps_in_the_queue(&device.client),
        [midi1_note_on(), midi1_note_off()].as_slice()
    );
}

/// A close that cannot wait for what is scheduled says so, naming the wait: the packets are an
/// hour away and the bound is short.
#[test]
fn close_names_the_wait_it_gave_up() {
    let _slot = crate::support::slot();
    let rig = Rig::with("giveup", |builder| {
        builder.close_timeout(Duration::from_millis(50))
    });
    let device = Device::ump("giveup", MidiVersion::Midi1, sink());
    let output = rig
        .client
        .open_output(&rig.listed(&device.listed_as()))
        .expect("an output");
    output
        .send_at(
            rig.client.now() + Duration::from_secs(3600),
            &[midi1_note_on()],
        )
        .expect("a scheduled send");
    assert!(matches!(
        output.close(),
        Err(Error::TimedOut { unsent, .. }) if unsent.lost == 1
    ));
}
