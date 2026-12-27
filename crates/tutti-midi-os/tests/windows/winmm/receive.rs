//! What arrives at an input.

use tutti_midi_os::Backend;
use tutti_midi_os::tutti_ump::MessageType;
use tutti_midi_os::tutti_ump::assembler::Step;
use tutti_midi_os::tutti_ump::midi1::channel_voice::{Message, NoteNumber};
use tutti_midi_os::tutti_ump::midi1::system::{self, RealTime};
use tutti_midi_os::tutti_ump::midi1::{MidiChannel, U7};
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_ump::sysex7::{self, Payload};

use super::support::{payload, peer_output, wait_listed};
use crate::support::{Pair, Rig, slot};

fn u7(n: u8) -> U7 {
    U7::new(n).unwrap()
}

/// What a note, a program change, a System Real Time message and a System Exclusive message longer
/// than a driver buffer arrive as: the packets of M2-104 sections 7.3, 7.6 and 7.7, in order, with
/// times that never pass the time they were read and never run backward.
#[test]
fn bytes_arrive_as_packets_in_order_with_times_that_do_not_run_backward() {
    let _slot = slot();
    let rig = Rig::open(Backend::WinMm, "recv");
    rig.ready();
    let pair = Pair::new("recv");
    wait_listed(&rig, &pair.second_name);
    let input = rig
        .client
        .open_input(&rig.port(&pair.second_name, |port| port.direction.is_input()))
        .expect("an input");
    let mut peer = peer_output(&pair.first_name);

    peer.send_channel_voice(
        MidiChannel::MIN,
        &Message::note_on(NoteNumber::new(60).unwrap(), u7(100)),
    )
    .expect("a note");
    peer.send_channel_voice(
        MidiChannel::new(3).unwrap(),
        &Message::ProgramChange(u7(10)),
    )
    .expect("a program change");
    peer.send_system(&system::Message::RealTime(RealTime::TimingClock))
        .expect("a clock");
    // More than one of the driver's buffers, so the message continues from one to the next.
    let body = payload(9000);
    let data: Vec<U7> = body.iter().copied().map(u7).collect();
    peer.send_sysex(Payload::from(&data[..])).expect("a sysex");

    let mut arrivals = Vec::new();
    let mut assembler = sysex7::Assembler::boxed(16_384, 1).expect("an assembler");
    let mut message = None;
    while message.is_none() {
        let Some(arrival) = input.next_event() else {
            rig.wait();
            continue;
        };
        arrivals.push(arrival);
        if arrival.ump.message_type() == MessageType::SysEx7
            && let Step::Complete(done) = assembler.push(arrival.ump)
        {
            message = Some(done.bytes().to_vec());
        }
    }
    let read_by = rig.client.now();
    let first_words: Vec<u32> = arrivals
        .iter()
        .take(3)
        .map(|arrival| arrival.ump.words()[0])
        .collect();
    assert_eq!(first_words, [0x2090_3C64, 0x20C3_0A00, 0x10F8_0000]);
    assert_eq!(
        message.as_deref(),
        Some(&body[..]),
        "the whole payload, in order"
    );
    assert!(arrivals.iter().all(|arrival| arrival.arrived_at <= read_by));
    assert!(
        arrivals
            .windows(2)
            .all(|pair| pair[0].arrived_at <= pair[1].arrived_at)
    );
    assert!(input.next_event().is_none(), "`next_event` never waits");
    assert_eq!(input.protocol(), Some(Protocol::Midi1));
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
    let rig = Rig::with(Backend::WinMm, "full", |builder| {
        builder.event_capacity(CAPACITY)
    });
    rig.ready();
    let pair = Pair::new("full");
    wait_listed(&rig, &pair.second_name);
    let input = rig
        .client
        .open_input(&rig.port(&pair.second_name, |port| port.direction.is_input()))
        .expect("an input");
    let mut peer = peer_output(&pair.first_name);
    for key in 0..SENT {
        peer.send_channel_voice(
            MidiChannel::MIN,
            &Message::note_on(
                NoteNumber::new(u8::try_from(key % 100).unwrap()).unwrap(),
                u7(100),
            ),
        )
        .expect("a note");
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
