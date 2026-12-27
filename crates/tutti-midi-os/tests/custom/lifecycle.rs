//! Closing, dropping and the threads of a backend.

use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use tutti_midi_os::custom::{Context, Listing};
use tutti_midi_os::{Builder, Client, Error, PortDirection, PortId};

use crate::loopback::{HANG_GUARD, Loopback, Rig, port};

/// The clock of a client counts from when it was opened, whatever its backend.
#[test]
fn the_clock_of_a_client_counts_from_its_opening() {
    let before = std::time::Instant::now();
    let rig = Rig::open(Vec::new());
    let after = std::time::Instant::now();
    let origin = rig
        .client
        .clock()
        .to_reading(tutti_midi_os::tutti_ump::Instant::from_micros(0));
    assert!(before <= origin && origin <= after);
}

/// Closing stops the backend once, and joins the thread it started.
#[test]
fn close_stops_the_backend_and_joins_its_thread() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    assert!(!rig.shared.thread_ended.load(Ordering::SeqCst));
    rig.client.close();
    assert_eq!(rig.shared.closes.load(Ordering::SeqCst), 1);
    assert!(
        rig.shared.thread_ended.load(Ordering::SeqCst),
        "joined by the close"
    );
    assert!(rig.client.is_closed());
}

/// Closing again, and dropping after a close, tell the backend nothing more.
#[test]
fn closing_twice_stops_the_backend_once() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    rig.client.close();
    rig.client.close();
    let shared = Arc::clone(&rig.shared);
    drop(rig);
    assert_eq!(shared.closes.load(Ordering::SeqCst), 1);
}

/// A handle keeps the client's state: the backend stops when the last of the client and its handles
/// is dropped, not before.
#[test]
fn the_last_drop_closes_the_client() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let shared = Arc::clone(&rig.shared);
    drop(rig);
    assert_eq!(
        shared.closes.load(Ordering::SeqCst),
        0,
        "the input is still open"
    );
    assert!(!input.is_closed());
    drop(input);
    assert_eq!(shared.closes.load(Ordering::SeqCst), 1);
    assert!(shared.thread_ended.load(Ordering::SeqCst));
}

/// The client's close lets go of every handle that is still open, once, before the backend is told.
#[test]
fn closing_the_client_releases_every_open_handle_once() {
    let rig = Rig::open(vec![
        port(1, PortDirection::Input),
        port(2, PortDirection::Output),
    ]);
    let _input = rig.client.open_input(PortId::from(1)).unwrap();
    let _output = rig.client.open_output(PortId::from(2)).unwrap();
    rig.client.close();
    assert_eq!(rig.shared.releases.load(Ordering::SeqCst), 2);
    rig.client.close();
    assert_eq!(rig.shared.releases.load(Ordering::SeqCst), 2);
}

/// The handles are let go before the backend is told to stop.
#[test]
fn the_handles_are_released_before_the_backend_is_closed() {
    let rig = Rig::open(vec![
        port(1, PortDirection::Input),
        port(2, PortDirection::Output),
    ]);
    let _input = rig.client.open_input(PortId::from(1)).unwrap();
    let _output = rig.client.open_output(PortId::from(2)).unwrap();
    rig.client.close();
    assert_eq!(rig.shared.releases_at_close.load(Ordering::SeqCst), 2);
}

/// A thread is named as `spawn` was told.
#[test]
fn a_spawned_thread_has_the_name_it_was_given() {
    let (sender, receiver) = mpsc::channel();
    let _client = Builder::new()
        .custom(|context: Context| {
            let thread = context.spawn("a name of its own", move |_stop| {
                let _ = sender.send(std::thread::current().name().map(str::to_owned));
                Ok(())
            })?;
            Ok(SpawnsThread(thread.into()))
        })
        .open()
        .unwrap();
    let name = receiver.recv_timeout(HANG_GUARD).expect("the thread runs");
    assert_eq!(name.as_deref(), Some("a name of its own"));
}

/// A thread that joins itself (a hook that closes the client runs on the backend's thread) waits
/// for nothing and leaves the join to the others: a later `join` from another thread still waits
/// for the thread, and ends at the bound while it runs.
#[test]
fn a_join_from_the_thread_itself_leaves_the_handle_to_wait() {
    let (own_result, own) = mpsc::channel();
    let (give, given) = mpsc::channel::<Arc<tutti_midi_os::custom::SpawnedThread>>();
    let (hand_over, handed) = mpsc::channel();
    let client = Builder::new()
        .close_timeout(std::time::Duration::from_millis(50))
        .custom(move |context: Context| {
            let thread = Arc::new(context.spawn("joins itself", move |stop| {
                let me = given.recv().expect("the handle of this thread");
                let _ = own_result.send(me.join());
                // The thread runs until the client closes.
                let _ = stop.wait_timeout(HANG_GUARD);
                Ok(())
            })?);
            let _ = give.send(Arc::clone(&thread));
            let _ = hand_over.send(Arc::clone(&thread));
            Ok(SpawnsThread(thread))
        })
        .open()
        .unwrap();
    let thread = handed
        .recv_timeout(HANG_GUARD)
        .expect("the thread's handle");
    assert!(matches!(
        own.recv_timeout(HANG_GUARD)
            .expect("the thread joined itself"),
        Ok(())
    ));
    assert!(
        matches!(thread.join(), Err(Error::TimedOut { .. })),
        "the thread is still running: a join from another thread waits for it"
    );
    client.close();
    assert!(thread.join().is_ok());
}

/// A handle that is dropped before the client closes is released by its drop, once, and the close
/// finds nothing more of it to release.
#[test]
fn a_dropped_handle_is_released_once_and_not_again_by_the_close() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    drop(rig.client.open_input(PortId::from(1)).unwrap());
    assert_eq!(rig.shared.releases.load(Ordering::SeqCst), 1);
    rig.client.close();
    assert_eq!(rig.shared.releases.load(Ordering::SeqCst), 1);
}

/// An error of the backend's close is the client's error.
#[test]
fn an_error_of_the_close_is_the_clients() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    *rig.shared.close_error.lock().unwrap() = Some(Error::ResourceBusy);
    rig.client.close();
    assert!(matches!(rig.client.error(), Some(Error::ResourceBusy)));
}

/// An error the body of a spawned thread returns ends the client with it, and calls the hook.
#[test]
fn an_error_of_a_thread_ends_the_client() {
    let (sender, receiver) = mpsc::channel();
    let client = Builder::new()
        .notify(move || {
            let _ = sender.send(());
        })
        .custom(|context: Context| {
            let thread = context.spawn("failing", |_stop| Err(Error::PermissionDenied))?;
            Ok(SpawnsThread(thread.into()))
        })
        .open()
        .unwrap();
    receiver
        .recv_timeout(HANG_GUARD)
        .expect("the hook is called");
    assert!(client.is_closed());
    assert!(matches!(client.error(), Some(Error::PermissionDenied)));
}

/// A panic of a spawned thread's body is contained and ends the client with `Panicked`.
#[test]
fn a_panic_of_a_thread_ends_the_client_with_panicked() {
    let (sender, receiver) = mpsc::channel();
    let client = Builder::new()
        .notify(move || {
            let _ = sender.send(());
        })
        .custom(|context: Context| {
            let thread = context.spawn("panicking", |_stop| panic!("the body panics"))?;
            Ok(SpawnsThread(thread.into()))
        })
        .open()
        .unwrap();
    receiver
        .recv_timeout(HANG_GUARD)
        .expect("the hook is called");
    assert!(matches!(client.error(), Some(Error::Panicked)));
}

/// A hook that panics is contained: the client ends with `Panicked`.
#[test]
fn a_hook_that_panics_ends_the_client_with_panicked() {
    let client = Builder::new()
        .notify(|| panic!("the hook panics"))
        .custom(|context: Context| {
            context.list(Listing::new(vec![port(1, PortDirection::Input)]));
            Ok(crate::loopback::Minimal)
        })
        .open()
        .unwrap();
    assert!(client.is_closed());
    assert!(matches!(client.error(), Some(Error::Panicked)));
}

/// A failure of the whole system ends the client and every handle, and is the client's error.
#[test]
fn a_failure_of_the_system_ends_the_client_and_its_handles() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let before = rig.hook_calls();
    rig.loopback().context.fail(Error::PermissionDenied);
    assert_eq!(rig.hook_calls(), before + 1);
    assert!(rig.client.is_closed() && input.is_closed());
    assert!(matches!(rig.client.error(), Some(Error::PermissionDenied)));
    assert!(matches!(input.error(), Some(Error::PermissionDenied)));
}

/// The hook of a client may close it from the backend's own thread, which is not joined by itself.
#[test]
fn a_hook_that_closes_the_client_on_the_backends_thread_does_not_wait_for_itself() {
    let slot: Arc<Mutex<Option<Arc<Client>>>> = Arc::new(Mutex::new(None));
    let (done, finished) = mpsc::channel();
    let client = Arc::new(
        Builder::new()
            .notify({
                let slot = Arc::clone(&slot);
                move || {
                    if let Some(client) = slot.lock().unwrap().as_ref() {
                        client.close();
                    }
                }
            })
            .custom(move |context: Context| {
                let thread = context.spawn("notifying", {
                    let context = context.clone();
                    move |_stop| {
                        // Waits for the test to give the client to the hook, then calls it.
                        let _ = finished.recv();
                        context.notify();
                        Ok(())
                    }
                })?;
                Ok(SpawnsThread(thread.into()))
            })
            .open()
            .unwrap(),
    );
    *slot.lock().unwrap() = Some(Arc::clone(&client));
    done.send(()).unwrap();
    // `close` joins the thread, which is in the hook: it would wait for itself if it did not skip it.
    client.close();
    assert!(client.is_closed());
    *slot.lock().unwrap() = None;
    drop(client);
}

/// A backend that is only a thread, to read what the thread does.
#[derive(Debug)]
struct SpawnsThread(Arc<tutti_midi_os::custom::SpawnedThread>);

impl tutti_midi_os::custom::ClientInterface for SpawnsThread {
    fn open_input(
        &self,
        _: tutti_midi_os::custom::OpenInput<'_>,
    ) -> Result<tutti_midi_os::custom::InputHandle, Error> {
        Err(Error::Unsupported("none"))
    }

    fn open_output(
        &self,
        _: tutti_midi_os::custom::OpenOutput<'_>,
    ) -> Result<tutti_midi_os::custom::OutputHandle, Error> {
        Err(Error::Unsupported("none"))
    }

    fn close(&self) -> Result<(), Error> {
        self.0.join()
    }
}

/// A backend and the client over it are `Send` and `Sync`, as the client documents.
#[test]
fn the_loopback_and_its_client_are_send_and_sync() {
    fn assert_send_and_sync<T: Send + Sync>() {}
    assert_send_and_sync::<Loopback>();
    assert_send_and_sync::<Client>();
}

/// A closed client lists nothing, queues no event and calls no hook: what a backend's thread still
/// does through its `Context` is dropped.
#[test]
fn a_closed_client_lists_and_notifies_nothing() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    rig.events();
    rig.client.close();
    let calls = rig.hook_calls();
    let context = rig.loopback().context.clone();
    context.list(Listing::new(vec![
        port(1, PortDirection::Input),
        port(2, PortDirection::Input),
    ]));
    context.notify();
    context.fail(Error::PermissionDenied);
    assert_eq!(rig.hook_calls(), calls);
    assert!(rig.events().is_empty());
    assert_eq!(rig.client.ports().len(), 1);
    assert!(
        rig.client.error().is_none(),
        "a later failure does not rewrite an end"
    );
}

/// The application's hook is dropped when the client closes, though a `Context` is still alive; and
/// when it ends on an error, after the one call of the hook that says so.
#[test]
fn the_hook_is_dropped_when_the_client_ends() {
    let token = Arc::new(());
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let open = |token: &Arc<()>, calls: &Arc<std::sync::atomic::AtomicUsize>| {
        Builder::new()
            .notify({
                let (token, calls) = (Arc::clone(token), Arc::clone(calls));
                move || {
                    let _pinned = &token;
                    calls.fetch_add(1, Ordering::SeqCst);
                }
            })
            .custom(|context: Context| Ok(KeepsContext(context)))
            .open()
            .unwrap()
    };
    let closed = open(&token, &calls);
    assert_eq!(Arc::strong_count(&token), 2);
    closed.close();
    assert_eq!(Arc::strong_count(&token), 1, "closed: the hook is gone");
    drop(closed);

    let failed = open(&token, &calls);
    let context = failed.as_custom::<KeepsContext>().unwrap().0.clone();
    context.fail(Error::PermissionDenied);
    context.fail(Error::ResourceBusy);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "the end that closed it called the hook once"
    );
    assert_eq!(Arc::strong_count(&token), 1, "ended: the hook is gone");
    assert!(matches!(failed.error(), Some(Error::PermissionDenied)));
}

/// A backend that only keeps its `Context`.
#[derive(Debug)]
struct KeepsContext(Context);

impl tutti_midi_os::custom::ClientInterface for KeepsContext {
    fn open_input(
        &self,
        _: tutti_midi_os::custom::OpenInput<'_>,
    ) -> Result<tutti_midi_os::custom::InputHandle, Error> {
        Err(Error::Unsupported("none"))
    }

    fn open_output(
        &self,
        _: tutti_midi_os::custom::OpenOutput<'_>,
    ) -> Result<tutti_midi_os::custom::OutputHandle, Error> {
        Err(Error::Unsupported("none"))
    }
}

/// A thread of a backend that waits on its `Stop` ends with the client, though the backend never
/// wakes it.
#[test]
fn a_thread_that_waits_on_its_stop_ends_with_the_close() {
    let (ended, finished) = mpsc::channel();
    let client = Builder::new()
        .custom(|context: Context| {
            let thread = context.spawn("waits", move |stop| {
                let set = stop.wait_timeout(HANG_GUARD);
                let _ = ended.send(set);
                Ok(())
            })?;
            Ok(SpawnsThread(thread.into()))
        })
        .open()
        .unwrap();
    client.close();
    assert!(
        finished.recv_timeout(HANG_GUARD).unwrap(),
        "the stop was set by the close"
    );
    assert!(client.error().is_none());
}

/// A thread that does not end does not hang the close: the join gives up at the close timeout and
/// the close reports it.
#[test]
fn a_thread_that_does_not_end_times_out_the_close() {
    let (release, released) = mpsc::channel::<()>();
    let client = Builder::new()
        .close_timeout(std::time::Duration::from_millis(20))
        .custom(|context: Context| {
            let thread = context.spawn("stuck", move |_stop| {
                let _ = released.recv();
                Ok(())
            })?;
            Ok(SpawnsThread(thread.into()))
        })
        .open()
        .unwrap();
    client.close();
    assert!(matches!(client.error(), Some(Error::TimedOut { .. })));
    release.send(()).unwrap();
}

/// A join that reached the bound keeps the thread: the next one waits for it again, and `Ok` says
/// the thread has ended.
#[test]
fn a_join_after_a_timeout_still_waits_for_the_thread() {
    let (release, released) = mpsc::channel::<()>();
    let (hand_over, handed) = mpsc::channel();
    let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let body_ended = Arc::clone(&ended);
    let client = Builder::new()
        .close_timeout(std::time::Duration::from_millis(20))
        .custom(move |context: Context| {
            let thread = Arc::new(context.spawn("stuck", move |_stop| {
                let _ = released.recv();
                body_ended.store(true, Ordering::SeqCst);
                Ok(())
            })?);
            let _ = hand_over.send(Arc::clone(&thread));
            Ok(SpawnsThread(thread))
        })
        .open()
        .unwrap();
    let thread = handed
        .recv_timeout(HANG_GUARD)
        .expect("the thread's handle");
    assert!(matches!(thread.join(), Err(Error::TimedOut { .. })));
    assert!(
        matches!(thread.join(), Err(Error::TimedOut { .. })),
        "the thread is still running"
    );
    release.send(()).unwrap();
    let guard = web_time::Instant::now() + HANG_GUARD;
    while thread.join().is_err() {
        assert!(web_time::Instant::now() < guard, "the thread ends");
    }
    assert!(ended.load(Ordering::SeqCst));
    assert!(thread.join().is_ok(), "and stays joined");
    client.close();
}

/// A backend whose close panics is contained: the client ends with `Panicked`.
#[test]
fn a_close_that_panics_ends_the_client_with_panicked() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    rig.shared.close_panics.store(true, Ordering::SeqCst);
    rig.client.close();
    assert!(matches!(rig.client.error(), Some(Error::Panicked)));
}

/// A release that panics is contained too, and the other handles are still let go.
#[test]
fn a_release_that_panics_is_contained() {
    let rig = Rig::open(vec![
        port(1, PortDirection::Input),
        port(2, PortDirection::Output),
    ]);
    let _input = rig.client.open_input(PortId::from(1)).unwrap();
    let _output = rig.client.open_output(PortId::from(2)).unwrap();
    rig.shared.release_panics.store(true, Ordering::SeqCst);
    rig.client.close();
    assert_eq!(rig.shared.releases.load(Ordering::SeqCst), 2);
    assert!(matches!(rig.client.error(), Some(Error::Panicked)));
}

/// A handle whose close panics is contained: the close is `Panicked`, the client ends with it, and
/// the handle is still let go.
#[test]
fn a_handle_close_that_panics_is_contained() {
    let rig = Rig::open(vec![
        port(1, PortDirection::Input),
        port(2, PortDirection::Output),
    ]);
    rig.shared.handle_close_panics.store(true, Ordering::SeqCst);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    assert!(matches!(input.close(), Err(Error::Panicked)));
    assert!(matches!(rig.client.error(), Some(Error::Panicked)));
    assert_eq!(rig.shared.releases.load(Ordering::SeqCst), 1);

    let rig = Rig::open(vec![port(2, PortDirection::Output)]);
    rig.shared.handle_close_panics.store(true, Ordering::SeqCst);
    let output = rig.client.open_output(PortId::from(2)).unwrap();
    assert!(matches!(output.close(), Err(Error::Panicked)));
    assert!(matches!(rig.client.error(), Some(Error::Panicked)));
}
