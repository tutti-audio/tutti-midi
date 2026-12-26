//! The application's hook may call the client, and what the backend lists is applied in order.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use tutti_midi_os::custom::Listing;
use tutti_midi_os::{Error, Event, PortDirection, PortId};

use crate::loopback::{HANG_GUARD, Loopback, NOTE, Shared, port, reentrant};

/// What a hook does to the client when it is called: opens a port, sends, and closes it.
struct Calls {
    opened: AtomicBool,
    sent: AtomicBool,
    closed: AtomicBool,
    output: Mutex<Option<tutti_midi_os::Output>>,
}

/// A client whose hook, on its first call, opens an input, sends on an output and closes the
/// client.
fn client_whose_hook_calls_it() -> (Arc<tutti_midi_os::Client>, Arc<Shared>, Arc<Calls>) {
    let calls = Arc::new(Calls {
        opened: AtomicBool::new(false),
        sent: AtomicBool::new(false),
        closed: AtomicBool::new(false),
        output: Mutex::new(None),
    });
    let first = Arc::new(AtomicBool::new(true));
    let (client, shared) = reentrant(
        vec![
            port(1, PortDirection::Input),
            port(2, PortDirection::Output),
        ],
        {
            let (calls, first) = (Arc::clone(&calls), first);
            move |client| {
                if !first.swap(false, Ordering::SeqCst) {
                    return;
                }
                calls
                    .opened
                    .store(client.open_input(PortId::from(1)).is_ok(), Ordering::SeqCst);
                if let Some(output) = calls.output.lock().unwrap().as_ref() {
                    calls
                        .sent
                        .store(output.send(&[NOTE]).is_ok(), Ordering::SeqCst);
                }
                client.close();
                calls.closed.store(client.is_closed(), Ordering::SeqCst);
            }
        },
    );
    *calls.output.lock().unwrap() = Some(client.open_output(PortId::from(2)).unwrap());
    (client, shared, calls)
}

/// Runs `trigger` on a thread and waits for it: a hook that deadlocks the caller fails here.
fn finishes(trigger: impl FnOnce() + Send + 'static) {
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        trigger();
        let _ = done.send(());
    });
    finished
        .recv_timeout(HANG_GUARD)
        .expect("the call returned: the hook did not wait for a lock the caller holds");
}

fn assert_all_ran(client: &tutti_midi_os::Client, calls: &Calls) {
    assert!(
        calls.opened.load(Ordering::SeqCst),
        "the hook opened an input"
    );
    assert!(calls.sent.load(Ordering::SeqCst), "the hook sent");
    assert!(
        calls.closed.load(Ordering::SeqCst),
        "the hook closed the client"
    );
    assert!(client.is_closed());
}

/// A hook called from a listing may open a port, send and close the client.
#[test]
fn a_hook_may_call_the_client_from_inside_list() {
    let (client, _shared, calls) = client_whose_hook_calls_it();
    let context = client.as_custom::<Loopback>().unwrap().context.clone();
    finishes(move || {
        context.list(Listing::new(vec![
            port(1, PortDirection::Input),
            port(2, PortDirection::Output),
            port(3, PortDirection::Input),
        ]));
    });
    assert_all_ran(&client, &calls);
}

/// A hook called by `notify` may do the same.
#[test]
fn a_hook_may_call_the_client_from_inside_notify() {
    let (client, _shared, calls) = client_whose_hook_calls_it();
    let context = client.as_custom::<Loopback>().unwrap().context.clone();
    finishes(move || context.notify());
    assert_all_ran(&client, &calls);
}

/// A hook called by the end of an input may do the same.
#[test]
fn a_hook_may_call_the_client_from_inside_fail() {
    let (client, shared, calls) = client_whose_hook_calls_it();
    let _input = client.open_input(PortId::from(1)).unwrap();
    let sink = client
        .as_custom::<Loopback>()
        .unwrap()
        .sink_of(PortId::from(1));
    finishes(move || sink.fail(Error::ResourceBusy));
    assert_all_ran(&client, &calls);
    assert!(shared.closes.load(Ordering::SeqCst) >= 1);
}

/// `list_with` applies a look and its update as one step: with several threads listing, the list
/// the client ends with is the last look applied, and the events replay to exactly that list.
#[test]
fn concurrent_listings_are_applied_in_the_order_they_were_looked_at() {
    let (client, _shared) = reentrant(Vec::new(), |_| {});
    let context = client.as_custom::<Loopback>().unwrap().context.clone();
    let listings = Arc::new(AtomicUsize::new(0));
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let (context, listings) = (context.clone(), Arc::clone(&listings));
            std::thread::spawn(move || {
                for _ in 0..200 {
                    let listings = Arc::clone(&listings);
                    // The look reads the counter: a later look has a larger number, and the list is
                    // the one port that number names.
                    context.list_with(move || {
                        let number = listings.fetch_add(1, Ordering::SeqCst) as u64;
                        Listing::new(vec![port(number % 7, PortDirection::Input)])
                    });
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let last = (listings.load(Ordering::SeqCst) as u64 - 1) % 7;
    assert_eq!(
        client
            .ports()
            .iter()
            .map(|port| port.id)
            .collect::<Vec<_>>(),
        vec![PortId::from(last)],
        "the list is the last look's"
    );
    // The events, as far as the queue kept them, replay to the same list.
    let mut present = BTreeSet::new();
    assert_eq!(client.losses().lost, 0, "every event was kept");
    while let Some(event) = client.next_event() {
        match event {
            Event::Present(port) => {
                present.insert(port.id);
            }
            Event::Gone(handle) => {
                present.remove(&handle);
            }
            _ => {}
        }
    }
    assert_eq!(present, BTreeSet::from([PortId::from(last)]));
}
