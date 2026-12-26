//! What an output sends.

use std::sync::mpsc::TrySendError;
use std::time::Duration;

use tutti_midi_os::Backend;
use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::tutti_units::Losses;
use tutti_midi_os::{Error, Output};

use super::support::{Peer, Received, endpoint_id};
use crate::support::{Pair, Rig, note, note_on, slot};

/// A MIDI 2.0 Note On, which a MIDI 1.0 port has no form of.
const NOTE_ON_2: Ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);

/// A client with an output to one end of a pair and a peer that reads the other end.
struct Wired {
    rig: Rig,
    _pair: Pair,
    peer: Peer,
    output: Output,
    /// The id of the endpoint the output sends to.
    id: String,
    /// The name of the pair's end the output sends to.
    first_name: String,
    received: Received,
    _receiver: tutti_midi_services::Connection,
}

impl Wired {
    /// The most words one call to the service carries.
    fn limit(&self) -> usize {
        let words = self
            .peer
            .sender(&self.id)
            .max_words_per_transmission()
            .expect("the limit");
        usize::try_from(words).expect("a count of words")
    }
}

fn rig(
    tag: &str,
    configure: impl FnOnce(tutti_midi_os::Builder) -> tutti_midi_os::Builder,
) -> Wired {
    let rig = Rig::with(Backend::MidiServices, tag, configure);
    rig.ready();
    let pair = Pair::new(tag);
    let first_name = pair.first_name.clone();
    let (first, second) = (
        rig.port(&pair.first_name, |_| true),
        rig.port(&pair.second_name, |_| true),
    );
    let output = rig.client.open_output(&first).expect("an output");
    let peer = Peer::open(&format!("{tag} peer"));
    let (receiver, received) = peer.receiver(&endpoint_id(&second));
    Wired {
        rig,
        _pair: pair,
        peer,
        output,
        id: endpoint_id(&first),
        first_name,
        received,
        _receiver: receiver,
    }
}

/// Packets sent arrive at the peer as sent, and a call that is more than one transmission is cut
/// between messages and arrives whole and in order.
#[test]
fn send_reaches_the_peer_in_order_across_transmissions() {
    let _slot = slot();
    let wired = rig("send", |builder| builder);
    wired.output.send(&[]).expect("nothing is sent");
    wired.output.send(&[note_on()]).expect("a send");
    assert_eq!(wired.received.next(), note_on());

    let limit = wired.limit();
    let many: Vec<Ump> = (0..limit + 5)
        .map(|key| note(u32::try_from(key % 100).unwrap()))
        .collect();
    wired
        .output
        .send(&many)
        .expect("a send of more than one transmission");
    for ump in &many {
        assert_eq!(wired.received.next(), *ump);
    }
    assert_eq!(
        wired.output.scheduled(),
        0,
        "the service holds what is scheduled"
    );
}

/// The service reports no protocol agreed for a loopback endpoint, so nothing is refused: a MIDI
/// 2.0 packet is sent with the MIDI 1.0 one before it, and arrives.
#[test]
fn a_midi2_packet_to_a_port_with_no_agreed_protocol_is_sent() {
    let _slot = slot();
    let wired = rig("form", |builder| builder);
    assert_eq!(wired.output.protocol(), None);
    wired
        .output
        .send(&[note_on(), NOTE_ON_2])
        .expect("nothing is refused where no protocol is agreed");
    assert_eq!(wired.received.next(), note_on());
    assert_eq!(wired.received.next(), NOTE_ON_2);
}

/// For `send_at` too: a Type 0x4 packet is scheduled and delivered, and none is
/// counted refused.
#[test]
fn send_at_sends_a_midi2_packet_where_no_protocol_is_agreed() {
    let _slot = slot();
    let wired = rig("refused", |builder| builder);
    let now = wired.rig.client.now();
    wired
        .output
        .send_at(now, &[NOTE_ON_2, note(7)])
        .expect("the call is taken");
    assert_eq!(wired.output.unsent().refused, 0);
    assert_eq!(wired.received.next(), NOTE_ON_2);
    assert_eq!(wired.received.next(), note(7));
}

/// `send_at` is delivered by the service in the order of the times, whatever order the calls came
/// in, and a time already past sends now. No time is asserted.
#[test]
fn send_at_delivers_in_the_order_of_the_times() {
    let _slot = slot();
    let wired = rig("order", |builder| builder);
    let now = wired.rig.client.now();
    wired
        .output
        .send_at(now + Duration::from_millis(400), &[note(2)])
        .expect("the later");
    wired
        .output
        .send_at(now + Duration::from_millis(200), &[note(1)])
        .expect("the earlier");
    wired
        .output
        .send_at(
            tutti_midi_os::tutti_ump::Instant::from_micros(0),
            &[note(0)],
        )
        .expect("a time already past");
    assert_eq!(wired.received.next(), note(0));
    assert_eq!(wired.received.next(), note(1));
    assert_eq!(wired.received.next(), note(2));
}

/// A time beyond the service's window refuses the whole call and returns every packet; nothing is
/// scheduled, so the next send is the first the peer reads.
#[test]
fn send_at_beyond_the_window_is_refused_whole() {
    let _slot = slot();
    let wired = rig("window", |builder| builder);
    let now = wired.rig.client.now();
    // The service schedules no further than 300 seconds ahead, and less on some builds.
    let packets = [note(1), note(2)];
    match wired
        .output
        .send_at(now + Duration::from_secs(600), &packets)
    {
        Err(TrySendError::Full(returned)) => assert_eq!(returned, packets),
        other => panic!("{other:?}"),
    }
    wired.output.send(&[note(3)]).expect("a send");
    assert_eq!(wired.received.next(), note(3));
}

/// A call that is more than one transmission cannot be scheduled: it is refused whole.
#[test]
fn send_at_of_more_than_one_transmission_is_refused_whole() {
    let _slot = slot();
    let wired = rig("wide", |builder| builder);
    let limit = wired.limit();
    let many: Vec<Ump> = (0..limit + 1).map(|_| note_on()).collect();
    let at = wired.rig.client.now() + Duration::from_millis(100);
    match wired.output.send_at(at, &many) {
        Err(TrySendError::Full(returned)) => assert_eq!(returned, many),
        other => panic!("{other:?}"),
    }
    assert!(wired.received.try_next().is_none());
}

/// `close` waits for what `send_at` scheduled to be delivered, and a close that reaches its bound
/// says what it waited for.
#[test]
fn close_waits_for_the_scheduled_packets_and_names_a_wait_that_gives_up() {
    let _slot = slot();
    let wired = rig("close", |builder| {
        builder.close_timeout(Duration::from_secs(2))
    });
    let now = wired.rig.client.now();
    wired
        .output
        .send_at(now + Duration::from_millis(300), &[note(1)])
        .expect("scheduled");
    wired.output.close().expect("a close that waited");
    assert_eq!(
        wired.received.next(),
        note(1),
        "what was scheduled was not discarded"
    );

    let wired = rig("giveup", |builder| {
        builder.close_timeout(Duration::from_millis(50))
    });
    let now = wired.rig.client.now();
    wired
        .output
        .send_at(now + Duration::from_secs(5), &[note(1)])
        .expect("scheduled");
    // The packets it gave up on are in the error: the output is consumed, and they are lost with it.
    assert!(matches!(
        wired.output.close(),
        Err(Error::TimedOut { unsent, .. }) if unsent == Losses::lost(1)
    ));
}

/// A close right at the time of the last packet ends when the client's clock reaches it, and the
/// packet is not lost: over a few closes, each of a packet scheduled a moment ahead, every one
/// reaches the peer.
#[test]
fn a_close_right_at_the_time_of_the_last_packet_loses_none() {
    let _slot = slot();
    let wired = rig("attime", |builder| builder);
    let output_port = wired
        .rig
        .port(&wired.first_name, |port| port.direction.is_output());
    for key in 0..8 {
        let output = wired
            .rig
            .client
            .open_output(&output_port)
            .expect("an output");
        let at = wired.rig.client.now() + Duration::from_millis(20);
        output.send_at(at, &[note(key)]).expect("scheduled");
        output.close().expect("a close that waited for the time");
        assert_eq!(wired.received.next(), note(key));
    }
}
