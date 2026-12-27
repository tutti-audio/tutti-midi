use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::Builder;
use crate::notify::Notify;
use crate::test_support::Fixture;

fn counted() -> (Notify, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    (
        Notify::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }),
        calls,
    )
}

/// What an output sink is told it lost is the output's `unsent`, and adds up.
#[test]
fn an_output_sink_counts_what_it_is_given_in_the_outputs_unsent() {
    let fixture = Fixture::new(&Builder::new());
    let (sink, state) = fixture.output();
    sink.lose(Losses::lost(2));
    sink.lose(Losses::refused(1));
    assert_eq!(state.unsent(), Losses::lost(2) + Losses::refused(1));
}

/// An output sink ends its output with the first error and calls the hook once; a later error and a
/// failure after the end do nothing.
#[test]
fn an_output_sink_ends_its_output_once() {
    let (hook, calls) = counted();
    let fixture = Fixture::with_hook(&Builder::new(), Some(hook));
    let (sink, state) = fixture.output();
    sink.fail(Error::ResourceBusy);
    sink.fail(Error::PermissionDenied);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(sink.is_closed() && state.status.is_closed());
    assert!(matches!(state.status.error(), Some(Error::ResourceBusy)));
    assert!(
        !fixture.context.is_closed(),
        "an output's failure is not the client's"
    );
}

/// An output the application closed takes no failure: it keeps no error and calls no hook.
#[test]
fn a_closed_output_sink_takes_no_failure() {
    let (hook, calls) = counted();
    let fixture = Fixture::with_hook(&Builder::new(), Some(hook));
    let (sink, state) = fixture.output();
    state.status.close();
    sink.fail(Error::PermissionDenied);
    assert!(state.status.error().is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// A closed client closes the sinks of its handles.
#[test]
fn a_closed_client_closes_the_sinks_of_its_handles() {
    let fixture = Fixture::new(&Builder::new());
    let (input, _) = fixture.input();
    let (output, _) = fixture.output();
    assert!(!input.is_closed() && !output.is_closed());
    fixture.core.close();
    assert!(input.is_closed() && output.is_closed());
}
