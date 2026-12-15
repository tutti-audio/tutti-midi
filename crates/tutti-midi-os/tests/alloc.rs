//! The delivery path allocates nothing once it is built.
//!
//! An input whose queue holds a burst: the crate's thread reads the burst from the sequencer and
//! queues each packet, and the application takes them with `next_event`. The thread's allocations
//! are counted from inside the `notify` hook, which runs on that thread, between the end of one
//! delivery and the end of the next; the application's, around the `next_event` calls. Neither may
//! grow with the number of packets.
//!
//! The binary holds one test, so the counts are of that test's threads alone. It needs `snd-seq`:
//! run it with `--features sequencer-tests`.
#![cfg(all(target_os = "linux", feature = "sequencer-tests"))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tutti_alsa::{Client as Peer, PortCaps, PortType};
use tutti_midi_os::tutti_ump::midi1::channel_voice::{Message as Voice, NoteNumber};
use tutti_midi_os::tutti_ump::midi1::{MidiChannel, U7};
use tutti_midi_os::{Builder, Event};

/// A bound that only guards a hang.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// The packets of the burst: more than a wake may allocate, and fewer than the kernel's input pool
/// of the sequencer client holds while the thread waits.
const BURST: usize = 128;

/// What the thread of a wake may allocate besides its packets: the buffers of a few waits. A
/// delivery that allocated per packet would pass the burst's size.
const WAKE_ALLOCATIONS: usize = 24;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

/// The system allocator, counting the allocations of each thread.
struct Counting;

fn count() {
    // `try_with`: a call during thread teardown finds no slot.
    let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
}

fn allocations() -> usize {
    ALLOCATIONS.with(Cell::get)
}

// SAFETY: every method forwards to `System` with the caller's arguments, and the count is a
// thread-local `Cell` of a `Copy` type, which needs no allocation to reach.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// What the hook, on the crate's thread, shares with the test.
struct Gate {
    /// Set once the first packet is in the queue and the burst is to be measured.
    armed: AtomicBool,
    /// Set once the burst is sent: the hook then measures the delivery.
    sent: AtomicBool,
    calls: AtomicUsize,
    /// The thread's allocation count when the first armed call began, and at the first call after
    /// the burst was sent.
    before: AtomicUsize,
    after: AtomicUsize,
    reached: mpsc::SyncSender<()>,
    release: Mutex<mpsc::Receiver<()>>,
    done: mpsc::SyncSender<()>,
    /// Called while not armed: the client has something to read.
    woken: mpsc::SyncSender<()>,
}

#[test]
fn delivering_a_burst_allocates_nothing_per_packet() {
    let (reached, reached_rx) = mpsc::sync_channel(1);
    let (release_tx, release) = mpsc::sync_channel(1);
    let (done, done_rx) = mpsc::sync_channel(1);
    let (woken, woken_rx) = mpsc::sync_channel(1);
    let gate = Arc::new(Gate {
        armed: AtomicBool::new(false),
        sent: AtomicBool::new(false),
        calls: AtomicUsize::new(0),
        before: AtomicUsize::new(0),
        after: AtomicUsize::new(0),
        reached,
        release: Mutex::new(release),
        done,
        woken,
    });
    let hook = {
        let gate = Arc::clone(&gate);
        move || {
            if !gate.armed.load(Ordering::SeqCst) {
                let _ = gate.woken.try_send(());
                return;
            }
            if gate.sent.load(Ordering::SeqCst) {
                if gate
                    .calls
                    .compare_exchange(1, 2, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    gate.after.store(allocations(), Ordering::SeqCst);
                    let _ = gate.done.try_send(());
                }
            } else if gate
                .calls
                .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                gate.before.store(allocations(), Ordering::SeqCst);
                let _ = gate.reached.try_send(());
                // The thread waits here, while the burst is sent to the sequencer.
                let _ = gate.release.lock().unwrap().recv_timeout(HANG_GUARD);
            }
        }
    };

    let name = format!("tmo-{}-alloc", std::process::id());
    let client = Builder::new()
        .name(&name)
        .event_capacity(BURST + 96)
        .notify(hook)
        .open()
        .expect("a client");
    let device_name = format!("{name}-device");
    let device = Peer::open_legacy(&device_name).expect("a peer");
    let port = device
        .open_port(
            "port",
            PortCaps::READ | PortCaps::SUBS_READ,
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .expect("a port");
    // The input is opened once the port is listed; the events are read for that.
    let listed = loop {
        let found = client
            .ports()
            .into_iter()
            .find(|listed| listed.name == format!("{device_name}: port"));
        if let Some(found) = found {
            break found;
        }
        woken_rx
            .recv_timeout(HANG_GUARD)
            .expect("the port is listed");
    };
    while let Some(event) = client.next_event() {
        let _ = matches!(event, Event::Ready);
    }
    let input = client.open_input(&listed).expect("an input");

    let note = Voice::note_on(NoteNumber::new(60).unwrap(), U7::new(100).unwrap());
    let send = || {
        device
            .send_channel_voice(port, MidiChannel::MIN, &note)
            .expect("a send");
    };
    // The first packet wakes the thread, whose hook then holds it.
    gate.armed.store(true, Ordering::SeqCst);
    send();
    reached_rx
        .recv_timeout(HANG_GUARD)
        .expect("the first packet");
    for _ in 1..BURST {
        send();
    }
    gate.sent.store(true, Ordering::SeqCst);
    release_tx.send(()).unwrap();
    done_rx
        .recv_timeout(HANG_GUARD)
        .expect("the burst is delivered");

    let thread = gate.after.load(Ordering::SeqCst) - gate.before.load(Ordering::SeqCst);
    assert!(
        thread <= WAKE_ALLOCATIONS,
        "the thread allocated {thread} times to deliver {BURST} packets"
    );

    // The application takes them after construction, allocating nothing.
    let mut taken = 0;
    let before = allocations();
    while input.next_event().is_some() {
        taken += 1;
    }
    let taken_allocations = allocations() - before;
    assert_eq!(taken, BURST);
    assert_eq!(input.losses().lost, 0);
    assert_eq!(taken_allocations, 0, "next_event allocated");
}
