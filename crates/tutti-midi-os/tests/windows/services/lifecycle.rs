//! Close, drop, and what ends a handle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TrySendError};
use std::sync::{Arc, OnceLock};

use tutti_midi_os::Backend;
use tutti_midi_os::tutti_ump::Instant;
use tutti_midi_os::{Builder, Client, Error, Event};

use super::support::{Peer, endpoint_id};
use crate::support::{HANG_GUARD, Pair, Rig, note_on, slot};

/// A closed client closes its handles; closing again does nothing; nothing of the client is an
/// error.
#[test]
fn close_is_idempotent_and_closes_every_handle() {
    let _slot = slot();
    let rig = Rig::open(Backend::MidiServices, "close");
    rig.ready();
    let pair = Pair::new("close");
    let second = rig.port(&pair.second_name, |_| true);
    let first = rig.port(&pair.first_name, |_| true);
    let input = rig.client.open_input(&second).expect("an input");
    let output = rig.client.open_output(&first).expect("an output");
    assert!(!rig.client.is_closed());
    rig.client.close();
    rig.client.close();
    assert!(rig.client.is_closed());
    assert!(input.is_closed() && output.is_closed());
    assert!(rig.client.error().is_none(), "closing is not an error");
    assert!(matches!(rig.client.open_input(&second), Err(Error::Closed)));
    assert!(matches!(rig.client.open_output(&first), Err(Error::Closed)));
    assert!(matches!(output.send(&[note_on()]), Err(Error::Closed)));
    assert!(matches!(
        output.send_at(Instant::from_micros(0), &[note_on()]),
        Err(TrySendError::Disconnected(_))
    ));
}

/// A handle keeps what it needs past the `Client` value: an input of a dropped client goes on
/// delivering, and the hook goes on being called.
#[test]
fn an_input_outlives_the_client_value() {
    let _slot = slot();
    let rig = Rig::open(Backend::MidiServices, "outlive");
    rig.ready();
    let pair = Pair::new("outlive");
    let (first, second) = (
        rig.port(&pair.first_name, |_| true),
        rig.port(&pair.second_name, |_| true),
    );
    let input = rig.client.open_input(&second).expect("an input");
    let (client, woken) = rig.split();
    drop(client);
    let peer = Peer::open("outlive peer");
    peer.sender(&endpoint_id(&first))
        .send(&note_on())
        .expect("a send");
    let arrival = loop {
        if let Some(arrival) = input.next_event() {
            break arrival;
        }
        woken.wait();
    };
    assert_eq!(arrival.ump, note_on());
}

/// The hook runs with no lock of the crate taken: it may read the client's events itself.
#[test]
fn the_hook_may_read_the_events() {
    let _slot = slot();
    let cell: Arc<OnceLock<Client>> = Arc::new(OnceLock::new());
    let (events, seen) = mpsc::channel();
    let client = {
        let cell = Arc::clone(&cell);
        Builder::new()
            .backend(Backend::MidiServices)
            .notify(move || {
                if let Some(client) = cell.get() {
                    while let Some(event) = client.next_event() {
                        let _ = events.send(event);
                    }
                }
            })
            .open()
            .expect("a client")
    };
    let _ = cell.set(client);
    loop {
        let event = seen
            .recv_timeout(HANG_GUARD)
            .expect("an event is read from the hook");
        if matches!(event, Event::Ready) {
            break;
        }
    }
}

/// A hook that panics ends the client with `Panicked`, which is no panic of the caller's.
#[test]
fn a_panicking_hook_ends_the_client_with_panicked() {
    let _slot = slot();
    let (wake, woken) = mpsc::sync_channel(1);
    let armed = Arc::new(AtomicBool::new(true));
    let client = Builder::new()
        .backend(Backend::MidiServices)
        .notify(move || {
            let _ = wake.try_send(());
            assert!(!armed.swap(false, Ordering::SeqCst), "the hook panics once");
        })
        .open()
        .expect("a client");
    woken.recv_timeout(HANG_GUARD).expect("the hook is called");
    // The signal came before the panic: the client ends within the hang guard.
    let start = std::time::Instant::now();
    while client.error().is_none() {
        assert!(start.elapsed() < HANG_GUARD, "the client ends");
        std::thread::yield_now();
    }
    assert!(matches!(client.error(), Some(Error::Panicked)));
    assert!(client.is_closed());
}

/// An endpoint that goes away ends the handles open on it with `NotFound` and tells the hook; the
/// output refuses what follows.
#[test]
fn handles_end_when_their_endpoint_goes() {
    let _slot = slot();
    let rig = Rig::open(Backend::MidiServices, "gone");
    rig.ready();
    let pair = Pair::new("gone");
    let (first, second) = (
        rig.port(&pair.first_name, |_| true),
        rig.port(&pair.second_name, |_| true),
    );
    let input = rig.client.open_input(&second).expect("an input");
    let output = rig.client.open_output(&first).expect("an output");
    drop(pair);
    rig.wait_until(|| input.is_closed() && output.is_closed());
    assert!(matches!(input.error(), Some(Error::NotFound(handle)) if handle == second.id));
    assert!(matches!(output.error(), Some(Error::NotFound(handle)) if handle == first.id));
    assert!(matches!(output.send(&[note_on()]), Err(Error::Closed)));
    assert!(matches!(
        output.send_at(Instant::from_micros(0), &[note_on()]),
        Err(TrySendError::Disconnected(_))
    ));
}

/// A client that closes lets go of its inputs: what the service delivers afterwards queues nothing
/// and calls no hook, and the input closes with no error.
#[test]
fn a_clients_close_lets_go_of_its_inputs() {
    let _slot = slot();
    let rig = Rig::open(Backend::MidiServices, "release");
    rig.ready();
    let pair = Pair::new("release");
    let (first, second) = (
        rig.port(&pair.first_name, |_| true),
        rig.port(&pair.second_name, |_| true),
    );
    let input = rig.client.open_input(&second).expect("an input");
    let peer = Peer::open("release peer");
    let (_receiver, received) = peer.receiver(&endpoint_id(&second));
    rig.client.close();
    let calls = rig.hook_calls();
    let sender = peer.sender(&endpoint_id(&first));
    for key in 0..3 {
        sender.send(&crate::support::note(key)).expect("a send");
    }
    // The other application got them, so they were delivered while the client was closed.
    for key in 0..3 {
        assert_eq!(received.next(), crate::support::note(key));
    }
    assert!(input.next_event().is_none());
    assert_eq!(
        rig.hook_calls(),
        calls,
        "the hook is silent after the close"
    );
    assert!(input.close().is_ok());
}
