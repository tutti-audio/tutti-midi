use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tutti_ump::Ump;
use tutti_ump::stream::Protocol;

use super::*;
use crate::PortHandle;
use crate::status::Status;

type Delivered = Delivery<Box<dyn FnMut() -> Option<Pairing>>>;

/// A delivery to a fresh input, whose pairing of the service's clock is `pairing`.
fn delivery(
    capacity: usize,
    hook: Option<Notify>,
    pairing: impl FnMut() -> Option<Pairing> + 'static,
) -> (Delivered, Arc<InputState>) {
    let state = Arc::new(InputState::new(
        PortHandle::from(1),
        Protocol::Midi1,
        capacity,
        Arc::new(Status::default()),
    ));
    let delivery = Delivery {
        state: Arc::clone(&state),
        notify: hook,
        clock: Clock::new(),
        frequency: TimestampFrequency::new(10_000_000).unwrap(),
        arrivals: Arrivals::default(),
        pair: Box::new(pairing) as Box<dyn FnMut() -> Option<Pairing>>,
    };
    (delivery, state)
}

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

fn message(ticks: u64, key: u32) -> Result<Message, Binding> {
    Ok(Message {
        timestamp: ticks,
        ump: Ump::masked([0x2090_0064 | (key << 8), 0, 0, 0]),
    })
}

fn words(state: &InputState) -> Vec<u32> {
    std::iter::from_fn(|| state.arrivals.pop())
        .map(|arrival| arrival.ump.words()[0])
        .collect()
}

/// Messages are queued in order with a time that is never after the time they were read and never
/// before the one ahead, whether the service's clock could be paired or not, and each calls the
/// hook once.
#[test]
fn messages_are_queued_in_order_with_times_that_do_not_run_backward() {
    for paired in [true, false] {
        let (hook, calls) = counting();
        let clock = Clock::new();
        let pairing = move || paired.then(|| Pairing::new(clock.now(), Duration::from_secs(5)));
        let (mut delivery, state) = delivery(16, Some(hook), pairing);
        delivery.deliver(message(50_000_000, 1));
        delivery.deliver(message(50_010_000, 2));
        delivery.deliver(message(40_000_000, 3));
        let read_by = delivery.clock.now();
        let arrivals: Vec<_> = std::iter::from_fn(|| state.arrivals.pop()).collect();
        assert_eq!(arrivals.len(), 3);
        assert!(arrivals.windows(2).all(|pair| pair[0].at <= pair[1].at));
        assert!(arrivals.iter().all(|arrival| arrival.at <= read_by));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }
}

/// A message the service delivered and the binding could not read is one loss, and the hook is told.
#[test]
fn an_unreadable_message_is_one_loss() {
    let (hook, calls) = counting();
    let (mut delivery, state) = delivery(16, Some(hook), || None);
    delivery.deliver(Err(Binding::NotAMessage { words: 3 }));
    assert_eq!(state.arrivals.losses().lost, 1);
    assert!(words(&state).is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// A queue that is full counts each message it could not take.
#[test]
fn a_full_queue_counts_each_message_it_refused() {
    let (mut delivery, state) = delivery(2, None, || None);
    for key in 0..5 {
        delivery.deliver(message(0, key));
    }
    assert_eq!(state.arrivals.losses().lost, 3);
    assert_eq!(words(&state).len(), 2);
}

/// An input its application closed, or its client, takes nothing more: nothing is queued or counted
/// and the hook is not called.
#[test]
fn a_closed_input_takes_nothing_and_does_not_call_the_hook() {
    let (hook, calls) = counting();
    let (mut delivery, state) = delivery(16, Some(hook), || None);
    state.status.close();
    delivery.deliver(message(0, 1));
    delivery.deliver(Err(Binding::NotAMessage { words: 3 }));
    assert!(words(&state).is_empty());
    assert_eq!(state.arrivals.losses().lost, 0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// A hook that panics is contained and ends the input with `Panicked`.
#[test]
fn a_hook_that_panics_ends_the_input() {
    let (mut delivery, state) =
        delivery(16, Some(Notify::new(|| panic!("the hook panics"))), || None);
    delivery.deliver(message(0, 1));
    assert!(matches!(state.status.error(), Some(Error::Panicked)));
    assert_eq!(words(&state).len(), 1, "the packet was queued first");
}
