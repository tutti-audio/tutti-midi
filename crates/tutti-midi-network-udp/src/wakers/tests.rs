use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Wake;

/// A waker that counts its wakes.
struct Counting(AtomicUsize);

impl Wake for Counting {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn counting() -> (Arc<Counting>, Waker) {
    let counter = Arc::new(Counting(AtomicUsize::new(0)));
    (counter.clone(), Waker::from(counter))
}

fn taken(set: &mut WakerSet) -> Vec<Waker> {
    let mut out = Vec::new();
    set.take_all_into(&mut out);
    out
}

#[test]
fn a_re_poll_with_another_waker_replaces_the_waker_of_the_same_future() {
    let mut set = WakerSet::new();
    let (first, first_waker) = counting();
    let (second, second_waker) = counting();
    let mut slot = None;
    assert!(set.register(&mut slot, &first_waker).is_none());
    // The replaced waker comes back for the caller to drop.
    assert!(set.register(&mut slot, &second_waker).is_some());
    taken(&mut set).into_iter().for_each(Waker::wake);
    assert_eq!(first.0.load(Ordering::SeqCst), 0);
    assert_eq!(second.0.load(Ordering::SeqCst), 1);
}

#[test]
fn the_same_waker_registered_again_is_kept_and_nothing_is_returned() {
    let mut set = WakerSet::new();
    let (_, waker) = counting();
    let mut slot = None;
    assert!(set.register(&mut slot, &waker).is_none());
    assert!(set.register(&mut slot, &waker).is_none());
    assert_eq!(taken(&mut set).len(), 1);
}

#[test]
fn a_waker_taken_by_a_wake_is_registered_again_under_the_same_id() {
    let mut set = WakerSet::new();
    let (_, waker) = counting();
    let mut slot = None;
    let _ = set.register(&mut slot, &waker);
    let id = slot;
    assert_eq!(taken(&mut set).len(), 1);
    let _ = set.register(&mut slot, &waker);
    assert_eq!(slot, id);
    assert_eq!(taken(&mut set).len(), 1);
}

#[test]
fn forgetting_removes_only_that_future_and_two_futures_get_two_ids() {
    let mut set = WakerSet::new();
    let (_, waker) = counting();
    let (mut a, mut b) = (None, None);
    let _ = set.register(&mut a, &waker);
    let _ = set.register(&mut b, &waker);
    assert_ne!(a, b);
    assert!(set.forget(a.unwrap()).is_some());
    assert!(set.forget(a.unwrap()).is_none());
    assert_eq!(taken(&mut set).len(), 1);
}

#[test]
fn taking_appends_to_the_wakers_already_in_the_buffer_and_empties_the_set() {
    let mut set = WakerSet::new();
    let (first, first_waker) = counting();
    let (second, second_waker) = counting();
    let (mut a, mut b) = (None, None);
    let _ = set.register(&mut a, &first_waker);
    let mut out = vec![second_waker.clone()];
    set.take_all_into(&mut out);
    assert_eq!(out.len(), 2);
    assert!(taken(&mut set).is_empty());
    out.into_iter().for_each(Waker::wake);
    assert_eq!(
        (
            first.0.load(Ordering::SeqCst),
            second.0.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    // A future that registers after the take is woken by the next one, not lost.
    let _ = set.register(&mut b, &second_waker);
    taken(&mut set).into_iter().for_each(Waker::wake);
    assert_eq!(second.0.load(Ordering::SeqCst), 2);
}

#[test]
fn waking_through_the_buffer_wakes_every_waker_once_and_hands_the_room_to_the_next_take() {
    let buffer = WakeBuffer::new();
    let mut set = WakerSet::new();
    let (counter, waker) = counting();
    let mut slots = [None; 3];
    for round in 1..=3 {
        for slot in &mut slots {
            let _ = set.register(slot, &waker);
        }
        let mut out = buffer.take();
        assert!(out.is_empty());
        set.take_all_into(&mut out);
        assert_eq!(out.len(), 3);
        buffer.wake(out);
        assert_eq!(counter.0.load(Ordering::SeqCst), 3 * round);
    }
    assert!(buffer.take().capacity() >= 3, "the room is kept");
}
