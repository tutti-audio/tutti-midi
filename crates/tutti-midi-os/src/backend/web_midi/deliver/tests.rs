use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::Builder;
use crate::notify::Notify;
use crate::test_support::Fixture;

/// An event whose bytes cannot be read is counted lost, and the notify function is called, as for
/// one that is queued. An event that completes no message calls nothing.
#[test]
fn the_notify_function_is_called_for_a_lost_event_as_for_a_queued_one() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let hook = Notify::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    let fixture = Fixture::with_hook(&Builder::new(), Some(hook));
    let (sink, state) = fixture.input();
    let mut reader = Reader::new();
    let mut give = |data| deliver(&sink, &mut reader, data, || sink.now());

    give(None);
    assert_eq!(state.losses(), Losses::lost(1));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Note On, key 60, velocity 100.
    give(Some(&[0x90, 0x3C, 0x64][..]));
    assert!(state.arrivals.pop().is_some());
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // A data byte with no status before it.
    give(Some(&[0x3C][..]));
    assert!(state.arrivals.pop().is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
