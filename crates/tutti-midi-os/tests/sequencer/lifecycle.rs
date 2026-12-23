//! Lifecycle: close, drop, and what a client holds of the sequencer.

use std::sync::{Arc, Mutex, OnceLock, Weak};

use tutti_alsa::{Client as Peer, MidiVersion};
use tutti_midi_os::{Builder, Client, Error, Event};

use crate::support::{Device, Rig, clients_named, sink, source, unique};

/// A closed client closes its handles; closing again does nothing; nothing of the client is an
/// error.
#[test]
fn close_is_idempotent_and_closes_every_handle() {
    let _slot = crate::support::slot();
    let rig = Rig::open("close");
    let device = Device::legacy("device", source());
    let input = rig
        .client
        .open_input(&rig.listed(&device.listed_as()))
        .expect("an input");
    assert!(!rig.client.is_closed());
    rig.client.close();
    rig.client.close();
    assert!(rig.client.is_closed());
    assert!(input.is_closed());
    assert!(rig.client.error().is_none(), "closing is not an error");
    assert!(matches!(rig.client.open_input(1_u64), Err(Error::Closed)));
    assert!(matches!(rig.client.open_output(1_u64), Err(Error::Closed)));
}

/// A client with no inputs holds one sequencer client (the announce client), an input holds one
/// more while it is open, and it is released when it closes.
#[test]
fn a_client_holds_a_sequencer_client_only_while_it_has_something_open() {
    let _slot = crate::support::slot();
    let rig = Rig::open("holds");
    let device = Device::legacy("device", source());
    let looker = Peer::open(&unique("looker"), MidiVersion::Midi2).expect("a peer");
    let port = rig.listed(&device.listed_as());

    let before = clients_named(&looker, &rig.name);
    assert_eq!(before.len(), 1, "the announce client");
    let input = rig.client.open_input(&port).expect("an input");
    let now = clients_named(&looker, &rig.name);
    let [released] = now
        .iter()
        .copied()
        .filter(|id| !before.contains(id))
        .collect::<Vec<_>>()[..]
    else {
        panic!("an input holds one client: {now:?}");
    };
    input.close().expect("a close");
    assert!(!clients_named(&looker, &rig.name).contains(&released));
    assert_eq!(clients_named(&looker, &rig.name), before);
}

/// The hook runs with no lock of the crate taken: it may read the client's events itself.
#[test]
fn the_hook_may_read_the_events() {
    let _slot = crate::support::slot();
    let (tx, rx) = std::sync::mpsc::channel();
    let slot: Arc<OnceLock<Weak<Client>>> = Arc::new(OnceLock::new());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let hook = {
        let slot = Arc::clone(&slot);
        let seen = Arc::clone(&seen);
        move || {
            let Some(client) = slot.get().and_then(Weak::upgrade) else {
                return;
            };
            while let Some(event) = client.next_event() {
                let ready = matches!(event, Event::Ready);
                seen.lock().unwrap().push(ready);
                if ready {
                    let _ = tx.send(());
                }
            }
        }
    };
    let client = Arc::new(
        Builder::new()
            .name(&unique("hook"))
            .notify(hook)
            .open()
            .expect("a client"),
    );
    slot.set(Arc::downgrade(&client))
        .expect("the slot is empty");
    // The hook may have run before the slot was set: a later change calls it again.
    let device = Device::legacy("device", source());
    rx.recv_timeout(crate::support::HANG_GUARD)
        .expect("the hook read Ready without a deadlock");
    drop(device);
    assert!(seen.lock().unwrap().iter().any(|ready| *ready));
}

/// A name the sequencer refuses is refused by `open` before it is opened.
#[test]
fn a_name_past_the_limit_is_refused() {
    let _slot = crate::support::slot();
    assert!(matches!(
        Builder::new().name(&"n".repeat(64)).open(),
        Err(Error::InvalidInput {
            setting: "name",
            ..
        })
    ));
}

/// `close` joins the thread: the thread owns the announce client, so the client is gone from the
/// sequencer when `close` returns, with no wait.
#[test]
fn close_joins_the_thread() {
    let _slot = crate::support::slot();
    let rig = Rig::open("join");
    let looker = Peer::open(&unique("looker"), MidiVersion::Midi2).expect("a peer");
    assert_eq!(clients_named(&looker, &rig.name).len(), 1);
    rig.client.close();
    assert!(clients_named(&looker, &rig.name).is_empty());
    rig.client.close();
}

/// The ALSA backend reports what it can do: it speaks MIDI 2.0, reports its ports' Endpoint info
/// and carries System Exclusive messages, and publishes.
#[test]
fn the_backend_reports_its_capabilities() {
    let _slot = crate::support::slot();
    let rig = Rig::open("caps");
    let capabilities = rig.client.capabilities();
    assert!(
        capabilities.has_virtual_endpoint()
            && capabilities.has_midi2()
            && capabilities.has_endpoint_info()
            && capabilities.has_sysex()
    );
    assert_eq!(rig.client.backend(), Some(tutti_midi_os::Backend::Alsa));
}

/// A handle keeps the client's thread past the `Client` value, and the drop of the last handle
/// joins it.
#[test]
fn the_last_handle_dropped_joins_the_thread() {
    let _slot = crate::support::slot();
    let rig = Rig::open("last");
    let device = Device::legacy("device", sink());
    let looker = Peer::open(&unique("looker"), MidiVersion::Midi2).expect("a peer");
    let output = rig
        .client
        .open_output(&rig.listed(&device.listed_as()))
        .expect("an output");
    let Rig { client, name, .. } = rig;
    drop(client);
    assert!(
        !clients_named(&looker, &name).is_empty(),
        "an open output keeps the client's thread"
    );
    drop(output);
    assert!(
        clients_named(&looker, &name).is_empty(),
        "the last handle's drop joined the thread"
    );
}

/// A hook that panics ends the client with `Panicked`, which is no panic of the caller's: the
/// thread is contained, and `close` joins it.
#[test]
fn a_panicking_hook_ends_the_client_with_panicked() {
    let _slot = crate::support::slot();
    let (called, hooked) = std::sync::mpsc::sync_channel(1);
    let client = Builder::new()
        .name(&unique("panic"))
        .notify(move || {
            let _ = called.try_send(());
            panic!("a hook that panics");
        })
        .open()
        .expect("a client");
    hooked
        .recv_timeout(crate::support::HANG_GUARD)
        .expect("the hook is called");
    // The thread has ended on the panic once it is joined.
    client.close();
    assert!(matches!(client.error(), Some(Error::Panicked)));
    assert!(client.is_closed());
}
