//! The start of the service: `open` returns at once and the start runs on a thread of the client's.

use std::time::Duration;

use tutti_midi_os::{Backend, Error};

use crate::support::{Rig, ServiceStopped, service_is, slot};

/// `open` returns, and the first listing is complete when `Ready` arrives.
#[test]
fn open_returns_and_ready_follows() {
    let _slot = slot();
    let rig = Rig::open(Backend::MidiServices, "start");
    assert!(!rig.client.is_closed());
    rig.ready();
    assert!(rig.client.error().is_none());
}

/// With the service stopped, `open` still returns, nothing can be opened until the service has
/// started, and `Ready` arrives after it: the service is running then.
#[test]
fn a_stopped_service_is_started_after_open_returns() {
    let _slot = slot();
    let _stopped = ServiceStopped::new();
    let rig = Rig::with(Backend::MidiServices, "stopped", |builder| {
        // Starting a stopped service took a little over ten seconds where it was measured.
        builder.start_timeout(Duration::from_secs(60))
    });
    assert!(matches!(rig.client.open_input(0_u64), Err(Error::NotReady)));
    rig.ready();
    assert!(rig.client.error().is_none());
    assert!(service_is("RUNNING"), "the start started the service");
}

/// A start that is not done within `start_timeout` ends the client with `TimedOut`, reported by
/// `error()` and the hook, and the client's close, which joins the start, returns once the call it
/// was in has. The bound is shorter than the call takes (starting the service, or only asking it,
/// is more than a millisecond), so no stopped service is needed.
#[test]
fn a_start_past_its_bound_ends_the_client() {
    let _slot = slot();
    let rig = Rig::with(Backend::MidiServices, "late", |builder| {
        builder.start_timeout(Duration::from_millis(1))
    });
    rig.wait_until(|| rig.client.error().is_some());
    assert!(matches!(
        rig.client.error(),
        Some(Error::TimedOut { waiting_for, .. }) if waiting_for.contains("start")
    ));
    assert!(rig.client.is_closed());
    rig.client.close();
}
