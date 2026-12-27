use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tutti_rt_panic::catch;

use super::*;
use crate::Builder;
use crate::notify::Notify;
use crate::test_support::Fixture;

fn counted() -> (Notify, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let hook = Notify::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    (hook, calls)
}

/// A loss is counted in the input and the notify function is called.
#[test]
fn a_loss_is_counted_and_notified() {
    let (hook, calls) = counted();
    let fixture = Fixture::with_hook(&Builder::new(), Some(hook));
    let (sink, state) = fixture.input();
    lose(&sink, Losses::lost(1));
    assert_eq!(state.losses(), Losses::lost(1));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// A callback that panics ends its input with [`Error::Panicked`] and the notify function is
/// called; one that returns leaves the input open.
#[test]
fn a_panic_out_of_a_callback_ends_the_input() {
    let (hook, calls) = counted();
    let fixture = Fixture::with_hook(&Builder::new(), Some(hook));
    let (sink, state) = fixture.input();

    assert_eq!(fail_on_panic(&sink, || 7), 7);
    assert!(!sink.is_closed());
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let panicked = catch(|| fail_on_panic(&sink, || panic!("the callback failed")));
    assert!(panicked.is_err());
    assert!(sink.is_closed());
    assert!(matches!(state.status.error(), Some(Error::Panicked)));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
