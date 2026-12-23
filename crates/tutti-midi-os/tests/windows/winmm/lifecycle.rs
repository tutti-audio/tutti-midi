//! Close, drop, and what ends a handle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TrySendError};
use std::sync::{Arc, OnceLock};

use tutti_midi_os::Backend;
use tutti_midi_os::tutti_ump::Instant;
use tutti_midi_os::{Builder, Client, Error, Event};

use super::support::wait_listed;
use crate::support::{HANG_GUARD, Pair, Rig, note, note_on, slot};

/// A closed client closes its handles and ends its thread; closing again does nothing; nothing of
/// the client is an error.
#[test]
fn close_is_idempotent_and_closes_every_handle() {
    let _slot = slot();
    let rig = Rig::open(Backend::WinMm, "close");
    rig.ready();
    let pair = Pair::new("close");
    wait_listed(&rig, &pair.first_name);
    let input = rig
        .client
        .open_input(&rig.port(&pair.second_name, |port| port.direction.is_input()))
        .expect("an input");
    let output = rig
        .client
        .open_output(&rig.port(&pair.first_name, |port| port.direction.is_output()))
        .expect("an output");
    rig.client.close();
    rig.client.close();
    assert!(rig.client.is_closed());
    assert!(input.is_closed() && output.is_closed());
    assert!(rig.client.error().is_none(), "closing is not an error");
    assert!(matches!(output.send(&[note_on()]), Err(Error::Closed)));
    assert!(matches!(
        output.send_at(Instant::from_micros(0), &[note_on()]),
        Err(TrySendError::Disconnected(_))
    ));
}

/// An input's `close` waits for the driver to confirm, and an input is open again afterwards.
#[test]
fn an_input_closes_and_opens_again() {
    let _slot = slot();
    let rig = Rig::open(Backend::WinMm, "reopen");
    rig.ready();
    let pair = Pair::new("reopen");
    wait_listed(&rig, &pair.second_name);
    let port = rig.port(&pair.second_name, |port| port.direction.is_input());
    let input = rig.client.open_input(&port).expect("an input");
    input.close().expect("the driver confirms the close");
    rig.client
        .open_input(&port)
        .expect("the port is free again")
        .close()
        .expect("a close");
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
            .backend(Backend::WinMm)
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

/// A hook that panics ends the client with `Panicked`, which is no panic of the caller's: the
/// thread is contained, and `close` joins it.
#[test]
fn a_panicking_hook_ends_the_client_with_panicked() {
    let _slot = slot();
    let (wake, woken) = mpsc::sync_channel(1);
    let armed = Arc::new(AtomicBool::new(true));
    let client = Builder::new()
        .backend(Backend::WinMm)
        .notify(move || {
            let _ = wake.try_send(());
            assert!(!armed.swap(false, Ordering::SeqCst), "the hook panics once");
        })
        .open()
        .expect("a client");
    woken.recv_timeout(HANG_GUARD).expect("the hook is called");
    let start = std::time::Instant::now();
    while client.error().is_none() {
        assert!(start.elapsed() < HANG_GUARD, "the client ends");
        std::thread::yield_now();
    }
    assert!(matches!(client.error(), Some(Error::Panicked)));
    assert!(client.is_closed());
    client.close();
}

/// A port that goes away ends the handles open on it with `NotFound` and tells the hook; the output
/// refuses what follows.
#[test]
fn handles_end_when_their_port_goes() {
    let _slot = slot();
    let rig = Rig::open(Backend::WinMm, "gone");
    rig.ready();
    let pair = Pair::new("gone");
    wait_listed(&rig, &pair.first_name);
    wait_listed(&rig, &pair.second_name);
    let second = rig.port(&pair.second_name, |port| port.direction.is_input());
    let first = rig.port(&pair.first_name, |port| port.direction.is_output());
    let input = rig.client.open_input(&second).expect("an input");
    let output = rig.client.open_output(&first).expect("an output");
    drop(pair);
    rig.wait_until(|| input.is_closed() && output.is_closed());
    assert!(matches!(input.error(), Some(Error::NotFound(handle)) if handle == second.id));
    assert!(matches!(output.error(), Some(Error::NotFound(handle)) if handle == first.id));
    assert!(matches!(output.send(&[note_on()]), Err(Error::Closed)));
}

/// A thread that panics in the hook releases the ports it owned: an output's `close` is answered
/// at once, not at its bound.
///
/// The hook is called by a listing only when the listing queued an event, so once a listing has
/// reported every port of the pair no later one calls it. The test therefore lists a second pair
/// after it arms the hook, which queues events whatever the first listing had.
#[test]
fn a_thread_that_panics_releases_its_outputs() {
    let _slot = slot();
    let (wake, woken) = mpsc::sync_channel(1);
    let armed = Arc::new(AtomicBool::new(false));
    let client = {
        let armed = Arc::clone(&armed);
        Builder::new()
            .backend(Backend::WinMm)
            .list_interval(crate::support::LIST_INTERVAL)
            .close_timeout(HANG_GUARD)
            .notify(move || {
                let _ = wake.try_send(());
                assert!(!armed.load(Ordering::SeqCst), "the hook panics");
            })
            .open()
            .expect("a client")
    };
    let pair = Pair::new("panic");
    // The listing the pair is in, which the hook is told of before it is armed.
    let port = loop {
        woken.recv_timeout(HANG_GUARD).expect("the hook is called");
        if let Some(port) = client
            .ports()
            .into_iter()
            .find(|port| port.name.contains(&pair.first_name) && port.direction.is_output())
        {
            break port;
        }
    };
    let output = client.open_output(&port).expect("an output");
    armed.store(true, Ordering::SeqCst);
    // A second pair is listed, whatever the first pair's other end did before: the hook is called,
    // and panics.
    let _second = Pair::new("panic2");
    let start = std::time::Instant::now();
    while client.error().is_none() {
        assert!(start.elapsed() < HANG_GUARD, "the thread panics");
        std::thread::yield_now();
    }
    assert!(matches!(client.error(), Some(Error::Panicked)));
    output.close().expect("the thread's end released the port");
}

/// A client that ends with packets scheduled counts them lost: the thread's end discards what its
/// outputs hold, and the handle, which is still open, reads the count.
#[test]
fn a_client_that_ends_counts_what_its_outputs_hold() {
    let _slot = slot();
    let rig = Rig::open(Backend::WinMm, "endwm");
    rig.ready();
    let pair = Pair::new("endwm");
    wait_listed(&rig, &pair.first_name);
    let output = rig
        .client
        .open_output(&rig.port(&pair.first_name, |port| port.direction.is_output()))
        .expect("an output");
    let later = rig.client.now() + std::time::Duration::from_secs(10);
    output
        .send_at(later, &[note(1), note(2)])
        .expect("scheduled");
    assert_eq!(output.unsent().lost, 0);
    rig.client.close();
    // The thread ended with the client, so the count is final though the handle is open.
    assert_eq!(output.unsent().lost, 2);
}

/// A client that closes lets go of its inputs: the port is released, what the driver delivers
/// afterwards queues nothing and calls no hook.
#[test]
fn a_clients_close_lets_go_of_its_inputs() {
    let _slot = slot();
    let rig = Rig::open(Backend::WinMm, "release");
    rig.ready();
    let pair = Pair::new("release");
    wait_listed(&rig, &pair.second_name);
    let input = rig
        .client
        .open_input(&rig.port(&pair.second_name, |port| port.direction.is_input()))
        .expect("an input");
    let (_peer_input, received) = super::support::peer_input(&pair.second_name);
    let mut peer = super::support::peer_output(&pair.first_name);
    rig.client.close();
    let calls = rig.hook_calls();
    for key in 0..3 {
        peer.send_channel_voice(
            tutti_midi_os::tutti_ump::midi1::MidiChannel::MIN,
            &tutti_midi_os::tutti_ump::midi1::channel_voice::Message::note_on(
                tutti_midi_os::tutti_ump::midi1::channel_voice::NoteNumber::new(key).unwrap(),
                tutti_midi_os::tutti_ump::midi1::U7::new(100).unwrap(),
            ),
        )
        .expect("a note");
    }
    // The other application got them, so they were delivered while the client was closed.
    for _ in 0..3 {
        received.next();
    }
    assert!(input.next_event().is_none());
    assert_eq!(
        rig.hook_calls(),
        calls,
        "the hook is silent after the close"
    );
    input.close().expect("the port was let go of");
}
