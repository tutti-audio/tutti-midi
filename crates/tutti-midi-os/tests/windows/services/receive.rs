//! What arrives at an input.

use tutti_midi_os::Backend;
use tutti_midi_os::tutti_ump::Ump;

use super::support::{Peer, endpoint_id};
use crate::support::{Pair, Rig, note, note_on, slot};

/// A MIDI 2.0 Note On: two words.
const NOTE_ON_2: Ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
/// A Flex Data Set Tempo: four words.
const TEMPO: Ump = Ump::masked([0xD010_0000, 0x02FA_F080, 0, 0]);

/// A packet of each length a UMP has arrives whole and in order, with times that never pass the
/// time it was read and never run backward.
#[test]
fn packets_arrive_whole_in_order_with_times_that_do_not_run_backward() {
    let _slot = slot();
    let rig = Rig::open(Backend::MidiServices, "recv");
    rig.ready();
    let pair = Pair::new("recv");
    let (a, b) = (
        rig.port(&pair.first_name, |_| true),
        rig.port(&pair.second_name, |_| true),
    );
    let input = rig.client.open_input(&b).expect("an input");
    let peer = Peer::open("recv peer");
    let sender = peer.sender(&endpoint_id(&a));

    let sent = [note_on(), NOTE_ON_2, TEMPO];
    for ump in &sent {
        sender.send(ump).expect("a send");
    }
    let mut arrivals = Vec::new();
    while arrivals.len() < sent.len() {
        match input.next_event() {
            Some(arrival) => arrivals.push(arrival),
            None => rig.wait(),
        }
    }
    let read_by = rig.client.now();
    assert_eq!(
        arrivals
            .iter()
            .map(|arrival| arrival.ump)
            .collect::<Vec<_>>(),
        sent
    );
    assert!(arrivals.iter().all(|arrival| arrival.arrived_at <= read_by));
    assert!(
        arrivals
            .windows(2)
            .all(|pair| pair[0].arrived_at <= pair[1].arrived_at)
    );
    assert!(input.next_event().is_none(), "`next_event` never waits");
    assert_eq!(input.protocol(), b.protocol);
    assert_eq!(input.port(), b.id);
}

/// The room of the queues: the client's events (the machine has its own ports) fit in it, and an
/// input's arrivals do not.
const CAPACITY: usize = 256;
/// More than the queue holds.
const SENT: usize = CAPACITY + 40;

/// The packets of `SENT` and `CAPACITY` that the queue lost, as the count counts them.
const LOST: u64 = (SENT - CAPACITY) as u64;

/// A queue that is full counts what it could not take, and what it took and what it lost are what
/// was sent.
#[test]
fn a_full_queue_counts_what_it_lost() {
    let _slot = slot();
    let rig = Rig::with(Backend::MidiServices, "full", |builder| {
        builder.event_capacity(CAPACITY)
    });
    rig.ready();
    let pair = Pair::new("full");
    let (a, b) = (
        rig.port(&pair.first_name, |_| true),
        rig.port(&pair.second_name, |_| true),
    );
    let input = rig.client.open_input(&b).expect("an input");
    let peer = Peer::open("full peer");
    let sender = peer.sender(&endpoint_id(&a));
    for key in 0..SENT {
        sender
            .send(&note(u32::try_from(key % 100).unwrap()))
            .expect("a send");
    }
    // Nothing is read, so the queue holds what it can and the rest are lost.
    rig.wait_until(|| input.losses().lost == LOST);
    let mut taken = 0;
    while input.next_event().is_some() {
        taken += 1;
    }
    assert_eq!(taken, CAPACITY);
    assert_eq!(
        input.losses().lost,
        LOST,
        "a loss is cumulative, never reset on read"
    );
}
