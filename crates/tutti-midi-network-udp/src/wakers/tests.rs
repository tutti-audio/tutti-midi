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

#[test]
fn a_re_poll_with_another_waker_replaces_the_waker_of_the_same_future() {
    let mut set = WakerSet::new();
    let (first, first_waker) = counting();
    let (second, second_waker) = counting();
    let mut slot = None;
    assert!(set.register(&mut slot, &first_waker).is_none());
    // The replaced waker comes back for the caller to drop.
    assert!(set.register(&mut slot, &second_waker).is_some());
    set.take_all().into_iter().for_each(Waker::wake);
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
    assert_eq!(set.take_all().len(), 1);
}

#[test]
fn a_waker_taken_by_a_wake_is_registered_again_under_the_same_id() {
    let mut set = WakerSet::new();
    let (_, waker) = counting();
    let mut slot = None;
    let _ = set.register(&mut slot, &waker);
    let id = slot;
    assert_eq!(set.take_all().len(), 1);
    let _ = set.register(&mut slot, &waker);
    assert_eq!(slot, id);
    assert_eq!(set.take_all().len(), 1);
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
    assert_eq!(set.take_all().len(), 1);
}
