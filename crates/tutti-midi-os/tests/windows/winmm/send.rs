//! What an output sends: every send is kept by the crate's thread and written when it is due.

use std::sync::mpsc::TrySendError;
use std::time::Duration;

use tutti_midi_os::Backend;
use tutti_midi_os::tutti_ump::midi1::channel_voice::{Message, NoteNumber};
use tutti_midi_os::tutti_ump::midi1::system::{self, RealTime};
use tutti_midi_os::tutti_ump::midi1::{MidiChannel, U7};
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_ump::tutti_units::Losses;
use tutti_midi_os::tutti_ump::{Instant, Ump};
use tutti_midi_os::{Builder, Error, Output};

use super::support::{PeerMessage, Received, payload, peer_input, sysex_packets, wait_listed};
use crate::support::{Pair, Rig, note, note_on, slot};

/// A MIDI 2.0 Note On, which a MIDI 1.0 port has no form of.
const NOTE_ON_2: Ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);

/// A client with an output to one end of a pair and a peer that reads the other end.
struct Wired {
    rig: Rig,
    _pair: Pair,
    output: Output,
    received: Received,
    _peer: tutti_winmm::Input,
}

fn wired(tag: &str, configure: impl FnOnce(Builder) -> Builder) -> Wired {
    let rig = Rig::with(Backend::WinMm, tag, configure);
    rig.ready();
    let pair = Pair::new(tag);
    wait_listed(&rig, &pair.first_name);
    let port = rig.port(&pair.first_name, |port| port.direction.is_output());
    let output = rig.client.open_output(&port).expect("an output");
    let (peer, received) = peer_input(&pair.second_name);
    Wired {
        rig,
        _pair: pair,
        output,
        received,
        _peer: peer,
    }
}

fn note_message(key: u8) -> PeerMessage {
    PeerMessage::ChannelVoice(
        MidiChannel::MIN,
        Message::note_on(NoteNumber::new(key).unwrap(), U7::new(100).unwrap()),
    )
}

/// A note, a System Real Time message and a program change sent arrive at the peer as the bytes
/// of MIDI 1.0, in order.
#[test]
fn send_reaches_the_peer() {
    let _slot = slot();
    let wired = wired("send", |builder| builder);
    assert_eq!(wired.output.protocol(), Some(Protocol::Midi1));
    wired.output.send(&[]).expect("nothing is sent");
    wired
        .output
        .send(&[
            note_on(),
            Ump::masked([0x10F8_0000, 0, 0, 0]),
            Ump::masked([0x20C3_0A00, 0, 0, 0]),
        ])
        .expect("a send");
    assert_eq!(wired.received.next(), note_message(60));
    assert_eq!(
        wired.received.next(),
        PeerMessage::System(system::Message::RealTime(RealTime::TimingClock))
    );
    assert!(
        matches!(wired.received.next(), PeerMessage::ChannelVoice(channel, Message::ProgramChange(_)) if channel == MidiChannel::new(3).unwrap())
    );
}

/// SysEx7 packets are joined into one System Exclusive message for the driver, which is handed it
/// whole, and the next message waits until the driver has given the first back: two messages, one
/// of them longer than a driver buffer, arrive whole and in order, with a note between them.
#[test]
fn sysex_packets_are_sent_as_one_message_each() {
    let _slot = slot();
    let wired = wired("sysex", |builder| builder);
    let (first, second) = (payload(10), payload(5000));
    let mut packets = sysex_packets(&first);
    packets.push(note_on());
    packets.extend(sysex_packets(&second));
    wired.output.send(&packets).expect("a send");
    let framed = |body: &[u8]| {
        let mut message = vec![0xF0];
        message.extend_from_slice(body);
        message.push(0xF7);
        message
    };
    assert_eq!(wired.received.sysex(), framed(&first));
    assert_eq!(wired.received.next(), note_message(60));
    assert_eq!(wired.received.sysex(), framed(&second));
}

/// A packet the MIDI 1.0 Protocol does not use (Type 0x4), or that has no bytes on the byte stream
/// (Flex Data, Type 0xD), is refused by name with its position and nothing is sent, not even the
/// packets before it; for `send_at` it is counted refused at the call and the rest is scheduled.
#[test]
fn a_packet_without_bytes_is_refused() {
    let _slot = slot();
    let wired = wired("form", |builder| builder);
    assert!(matches!(
        wired.output.send(&[note_on(), NOTE_ON_2]),
        Err(Error::NotInProtocol {
            index: 1,
            protocol: Protocol::Midi1
        })
    ));
    assert!(matches!(
        wired
            .output
            .send(&[note_on(), Ump::masked([0xD010_0000, 0x02FA_F080, 0, 0])]),
        Err(Error::NoByteStreamForm { index: 1 })
    ));
    wired
        .output
        .send_at(wired.rig.client.now(), &[NOTE_ON_2, note(7)])
        .expect("the call is taken");
    assert_eq!(wired.output.unsent().refused, 1);
    assert_eq!(
        wired.received.next(),
        note_message(7),
        "nothing of the refused call was sent first"
    );
}

/// `send_at` holds the packets until their time and delivers them in the order of the times,
/// whatever order the calls came in; a time already past is sent at once. The call never waits, and
/// `scheduled` counts what the crate holds.
#[test]
fn send_at_holds_the_packets_and_delivers_them_in_the_order_of_the_times() {
    let _slot = slot();
    let wired = wired("order", |builder| builder);
    let now = wired.rig.client.now();
    wired
        .output
        .send_at(now + Duration::from_millis(600), &[note(2), note(3)])
        .expect("the later");
    wired
        .output
        .send_at(now + Duration::from_millis(300), &[note(1)])
        .expect("the earlier");
    assert_eq!(wired.output.scheduled(), 3, "what the crate holds");
    wired
        .output
        .send_at(Instant::from_micros(0), &[note(0)])
        .expect("a time already past");
    for key in 0..4 {
        assert_eq!(wired.received.next(), note_message(key));
    }
    wired.rig.wait_until(|| wired.output.scheduled() == 0);
}

/// A schedule that has no room for a call refuses it whole and returns every packet; `send`
/// takes the whole messages that fit and says how many.
#[test]
fn a_full_schedule_refuses_whole_and_send_takes_the_prefix() {
    let _slot = slot();
    let wired = wired("room", |builder| builder.scheduled_capacity(3));
    let later = wired.rig.client.now() + Duration::from_secs(30);
    let calls = [note(1), note(2)];
    wired.output.send_at(later, &calls).expect("two of three");
    let more = [note(3), note(4)];
    match wired.output.send_at(later, &more) {
        Err(TrySendError::Full(returned)) => assert_eq!(returned, more),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        wired.output.scheduled(),
        2,
        "nothing of the refused call is kept"
    );
    // One place is left: a send of three packets takes one and says so.
    assert!(matches!(
        wired.output.send(&[note(5), note(6), note(7)]),
        Err(Error::WouldBlock { taken: 1 })
    ));
    assert_eq!(wired.received.next(), note_message(5));
}

/// `close` waits for what `send_at` scheduled to be written, and a close that reaches its bound
/// says what it waited for and discards what was left: the peer never reads it.
#[test]
fn close_waits_for_the_scheduled_packets_and_names_a_wait_that_gives_up() {
    let _slot = slot();
    let waiting = wired("close", |builder| {
        builder.close_timeout(Duration::from_secs(5))
    });
    let now = waiting.rig.client.now();
    waiting
        .output
        .send_at(now + Duration::from_millis(300), &[note(1)])
        .expect("scheduled");
    waiting.output.close().expect("a close that waited");
    assert_eq!(
        waiting.received.next(),
        note_message(1),
        "what was scheduled was not discarded"
    );

    let giving_up = wired("giveup", |builder| {
        builder.close_timeout(Duration::from_millis(50))
    });
    let now = giving_up.rig.client.now();
    giving_up
        .output
        .send_at(now + Duration::from_secs(60), &[note(1)])
        .expect("scheduled");
    // The packet it gave up on is lost with the output, and the error says so.
    assert!(matches!(
        giving_up.output.close(),
        Err(Error::TimedOut { unsent, .. }) if unsent == Losses::lost(1)
    ));
}

/// A long System Exclusive message on one output, with a note behind it, and a note on another:
/// each output's packets arrive whole and in order, and nothing is lost. How long the second note
/// waits is the driver's, which may hold the thread inside `midiOutLongMsg` for a large message, so
/// no time or order across the two outputs is asserted.
#[test]
fn a_long_sysex_on_one_output_loses_and_reorders_nothing_on_either() {
    let _slot = slot();
    let rig = Rig::with(Backend::WinMm, "flight", |builder| {
        builder.scheduled_capacity(20_000)
    });
    rig.ready();
    let (first, second) = (Pair::new("flight1"), Pair::new("flight2"));
    wait_listed(&rig, &first.first_name);
    wait_listed(&rig, &second.first_name);
    let open = |pair: &Pair| {
        rig.client
            .open_output(&rig.port(&pair.first_name, |port| port.direction.is_output()))
            .expect("an output")
    };
    let (out1, out2) = (open(&first), open(&second));
    let (_peer1, received1) = peer_input(&first.second_name);
    let (_peer2, received2) = peer_input(&second.second_name);
    // The longest message the joiner takes, then a note behind it on the same output.
    let mut behind = sysex_packets(&payload(60_000));
    behind.push(note(1));
    out1.send(&behind).expect("the message and the note");
    out2.send(&[note(2)]).expect("a note on the other output");
    assert_eq!(received2.next(), note_message(2));
    assert_eq!(received1.sysex().len(), 60_002);
    assert_eq!(received1.next(), note_message(1));
    assert_eq!((out1.unsent().lost, out2.unsent().lost), (0, 0));
}
