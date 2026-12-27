use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tutti_ump::midi1::channel_voice::{self, NoteNumber};
use tutti_ump::midi1::system::{self, RealTime};
use tutti_ump::midi1::{MidiChannel, U7};

use super::*;
use crate::Builder;
use crate::input_state::InputState;
use crate::notify::Notify;
use crate::test_support::Fixture;

/// A delivery to a fresh input; the fixture is what keeps the client's state alive.
fn delivery(capacity: usize, hook: Option<Notify>) -> (Delivery, Arc<InputState>, Fixture) {
    let fixture = Fixture::with_hook(&Builder::new().event_capacity(capacity), hook);
    let (sink, state) = fixture.input();
    let delivery = Delivery {
        started: Arc::new(sink.now().into()),
        port_start: None,
        sink,
        reader: Reader::new(),
    };
    (delivery, state, fixture)
}

/// A hook that counts its calls.
fn counting() -> (Notify, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let hook = {
        let calls = Arc::clone(&calls);
        Notify::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
        })
    };
    (hook, calls)
}

fn note_on() -> Event<'static> {
    Event::ChannelVoice {
        channel: MidiChannel::MIN,
        message: channel_voice::Message::note_on(
            NoteNumber::new(60).unwrap(),
            U7::new(100).unwrap(),
        ),
        timestamp: Duration::ZERO,
    }
}

fn words(state: &InputState) -> Vec<u32> {
    std::iter::from_fn(|| state.arrivals.pop())
        .map(|arrival| arrival.ump.words()[0])
        .collect()
}

/// A note, a System Real Time message and a System Exclusive message split over two driver buffers
/// are the packets of M2-104 sections 7.3, 7.6 and 7.7, with times that never run backward and a
/// call of the hook for each event that queued one.
#[test]
fn events_become_packets_and_each_that_queued_one_calls_the_hook() {
    let (hook, calls) = counting();
    let (mut delivery, state, _fixture) = delivery(16, Some(hook));
    delivery.deliver(note_on());
    delivery.deliver(Event::System {
        message: system::Message::RealTime(RealTime::TimingClock),
        timestamp: Duration::ZERO,
    });
    delivery.deliver(Event::Long {
        data: &[0xF0, 0x7E, 0x7F],
        timestamp: Duration::ZERO,
    });
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "a message in progress queued nothing"
    );
    delivery.deliver(Event::Long {
        data: &[0x06, 0x01, 0xF7],
        timestamp: Duration::ZERO,
    });
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let arrivals: Vec<_> = std::iter::from_fn(|| state.arrivals.pop()).collect();
    assert_eq!(
        arrivals
            .iter()
            .map(|arrival| arrival.ump.words()[..].to_vec())
            .collect::<Vec<_>>(),
        [
            vec![0x2090_3C64],
            vec![0x10F8_0000],
            vec![0x3004_7E7F, 0x0601_0000]
        ]
    );
    assert!(
        arrivals
            .windows(2)
            .all(|pair| pair[0].arrived_at <= pair[1].arrived_at)
    );
    assert!(
        arrivals
            .iter()
            .all(|arrival| arrival.arrived_at <= delivery.sink.now())
    );
}

/// The driver's notice of an invalid message counts one loss and queues nothing; its notice of a
/// broken System Exclusive message counts one and forgets the message in progress, so the rest of
/// it is not read as a message.
#[test]
fn an_invalid_message_is_one_loss_and_a_broken_sysex_forgets_what_was_read() {
    let (hook, calls) = counting();
    let (mut delivery, state, _fixture) = delivery(16, Some(hook));
    delivery.deliver(Event::Error {
        message: 0x40,
        timestamp: Duration::ZERO,
    });
    assert_eq!(state.losses().lost, 1);
    delivery.deliver(Event::Long {
        data: &[0xF0, 0x7E, 0x7F],
        timestamp: Duration::ZERO,
    });
    delivery.deliver(Event::LongError {
        data: &[],
        timestamp: Duration::ZERO,
    });
    assert_eq!(state.losses().lost, 2);
    delivery.deliver(Event::Long {
        data: &[0x06, 0x01, 0xF7],
        timestamp: Duration::ZERO,
    });
    assert!(
        words(&state).is_empty(),
        "the end of a forgotten message completes nothing"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "a loss is told to the hook, a broken message's tail is not"
    );
}

/// The queue that is full counts each packet it could not take.
#[test]
fn a_full_queue_counts_each_packet_it_refused() {
    let (mut delivery, state, _fixture) = delivery(2, None);
    for _ in 0..5 {
        delivery.deliver(note_on());
    }
    assert_eq!(state.losses().lost, 3);
    assert_eq!(words(&state).len(), 2);
}

/// The port closing under the input ends it with the driver's close named, and tells the hook once.
#[test]
fn the_driver_closing_the_port_ends_the_input_and_notifies_the_hook() {
    let (hook, calls) = counting();
    let (mut delivery, state, _fixture) = delivery(16, Some(hook));
    delivery.deliver(Event::Closed);
    assert!(state.status.is_closed());
    assert!(matches!(
        state.status.error(),
        Some(Error::Os {
            call: "MIM_CLOSE",
            ..
        })
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// An input its application closed, or its client, takes nothing more: nothing is queued and the
/// hook is not called.
#[test]
fn a_closed_input_takes_nothing_and_does_not_call_the_hook() {
    let (hook, calls) = counting();
    let (mut delivery, state, _fixture) = delivery(16, Some(hook));
    state.status.close();
    delivery.deliver(note_on());
    delivery.deliver(Event::Closed);
    assert!(words(&state).is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(state.status.error().is_none());
}

/// A hook that panics is contained and ends the input with `Panicked`.
#[test]
fn a_hook_that_panics_ends_the_input() {
    let (mut delivery, state, _fixture) =
        delivery(16, Some(Notify::new(|| panic!("the hook panics"))));
    delivery.deliver(note_on());
    assert!(matches!(state.status.error(), Some(Error::Panicked)));
    assert_eq!(words(&state), [0x2090_3C64], "the packet was queued first");
    assert!(state.status.is_closed());
}
