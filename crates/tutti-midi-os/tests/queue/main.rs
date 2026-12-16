//! The queue between the thread that delivers and the reader: order, capacity, the refusals it
//! counts, and that a
//! delivery never allocates once the queue is made; and the same of the packing of MIDI 1.0 bytes
//! into UMP and back that a byte-stream backend does on its way to the queue.
//!
//! The queue, the hook and the packing are private to the crate; this binary compiles their source files, so
//! what it tests is the code the crate ships. Its own binary, because the counting allocator is
//! global.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use tutti_ump::tutti_units::Losses;

// What `notify` asks of a hook is the crate's own bound, whose file is its own.
#[path = "../../src/custom/wasm_not_send_sync.rs"]
#[expect(
    unreachable_pub,
    reason = "the file is the crate's own, where the trait is public"
)]
mod wasm_not_send_sync;

mod custom {
    pub(crate) use crate::wasm_not_send_sync::WasmNotSendSync;
}

#[path = "../../src/notify.rs"]
mod notify;

#[path = "../../src/queue.rs"]
mod queue;

#[path = "../../src/midi1/bytes.rs"]
#[expect(
    dead_code,
    reason = "the file is the crate's own, of which this binary tests a part"
)]
mod bytes;

use bytes::{Reader, Wire, Writer};
use crossbeam_queue::ArrayQueue;
use notify::Notify;
use queue::push_or_lose;
use tutti_rt_gauge::Tally;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

/// The system allocator, counting the allocations of each thread.
struct Counting;

fn count() {
    // `try_with`: a call during thread teardown finds no slot.
    let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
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

/// How many times the calling thread allocated while `body` ran.
fn allocations<R>(body: impl FnOnce() -> R) -> (R, usize) {
    let before = ALLOCATIONS.with(Cell::get);
    let result = body();
    (result, ALLOCATIONS.with(Cell::get) - before)
}

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The queue of an input and the count of what it refused.
fn queue<T>(capacity: usize) -> (ArrayQueue<T>, Tally<Losses>) {
    (ArrayQueue::new(capacity), Tally::new())
}

/// Items leave in the order they came.
#[test]
fn items_leave_oldest_first() {
    let (queue, lost) = queue(8);
    for n in 0..3 {
        assert!(push_or_lose(&queue, &lost, n));
    }
    assert_eq!(queue.pop(), Some(0));
    // A push between pops lands behind what is still in the queue.
    assert!(push_or_lose(&queue, &lost, 3));
    assert_eq!(
        std::iter::from_fn(|| queue.pop()).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(queue.pop(), None);
}

/// The capacity bounds the queue: a push past it is refused and counted, and a pop makes room.
#[test]
fn the_capacity_bounds_the_whole_queue() {
    let (queue, lost) = queue(3);
    assert!(push_or_lose(&queue, &lost, 1));
    assert!(push_or_lose(&queue, &lost, 2));
    assert_eq!(queue.pop(), Some(1));
    assert!(push_or_lose(&queue, &lost, 3));
    assert!(push_or_lose(&queue, &lost, 4));
    assert!(!push_or_lose(&queue, &lost, 5), "three held");
    assert_eq!(lost.get(), Losses::lost(1));
    assert_eq!(
        std::iter::from_fn(|| queue.pop()).collect::<Vec<_>>(),
        [2, 3, 4]
    );
}

/// A loss is counted once, where it happens, and is not reset by a read.
#[test]
fn a_loss_is_counted_once_and_kept() {
    let (queue, lost) = queue(1);
    assert!(push_or_lose(&queue, &lost, 'a'));
    assert!(!push_or_lose(&queue, &lost, 'b'));
    assert!(!push_or_lose(&queue, &lost, 'c'));
    assert_eq!(lost.get(), Losses::lost(2));
    assert_eq!(queue.pop(), Some('a'));
    assert_eq!(lost.get(), Losses::lost(2));
    lost.add(Losses::lost(3));
    assert_eq!(lost.get(), Losses::lost(5));
}

/// A hook that panics is contained, and the caller is told it did not return; one that returns is
/// not reported.
#[test]
fn a_hook_that_panics_is_contained_and_reported() {
    assert!(Notify::new(|| {}).call_contained());
    assert!(!Notify::new(|| panic!("the hook panics")).call_contained());
}

/// An empty queue answers at once.
#[test]
fn an_empty_queue_answers_none() {
    let (queue, lost): (ArrayQueue<u8>, _) = queue(2);
    assert_eq!(queue.pop(), None);
    assert_eq!(lost.get(), Losses::ZERO);
}

/// The hook is called when asked, and may push to and pop from the queue.
#[test]
fn the_hook_may_use_the_queue() {
    let (queue, lost) = queue(4);
    let (queue, lost) = (Arc::new(queue), Arc::new(lost));
    let seen = Arc::new(AtomicUsize::new(0));
    let notify = {
        let (queue, lost) = (Arc::clone(&queue), Arc::clone(&lost));
        let seen = Arc::clone(&seen);
        Notify::new(move || {
            while queue.pop().is_some() {
                seen.fetch_add(1, Ordering::SeqCst);
            }
            push_or_lose(&queue, &lost, 99);
        })
    };
    assert!(push_or_lose(&queue, &lost, 1));
    assert!(push_or_lose(&queue, &lost, 2));
    notify.call();
    assert_eq!(seen.load(Ordering::SeqCst), 2);
    assert_eq!(queue.pop(), Some(99));
}

/// A producer and a reader on two threads: every item the queue kept arrives once, in order, and
/// every item it refused is counted. The counts are fixed; nothing is timed.
#[test]
fn a_producer_and_a_reader_lose_nothing_they_were_not_told_of() {
    const SENT: u32 = 20_000;
    let (queue, lost) = queue(64);
    let (queue, lost) = (Arc::new(queue), Arc::new(lost));
    let done = Arc::new(AtomicBool::new(false));
    let producer = {
        let (queue, lost) = (Arc::clone(&queue), Arc::clone(&lost));
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            let mut refused = 0_u64;
            for n in 0..SENT {
                if !push_or_lose(&queue, &lost, n) {
                    refused += 1;
                }
            }
            done.store(true, Ordering::SeqCst);
            refused
        })
    };
    let mut received = Vec::new();
    loop {
        // Read `done` first: items pushed before it was set are all visible after it.
        let finished = done.load(Ordering::SeqCst);
        while let Some(n) = queue.pop() {
            received.push(n);
        }
        if finished {
            break;
        }
        std::thread::yield_now();
    }
    let refused = producer.join().unwrap();
    assert_eq!(refused, lost.get().lost);
    assert_eq!(
        u64::try_from(received.len()).unwrap() + refused,
        u64::from(SENT)
    );
    assert!(
        received.windows(2).all(|pair| pair[0] < pair[1]),
        "in order"
    );
}

/// A push and a pop allocate nothing once the queue is made: the delivery path of an input.
#[test]
fn a_push_and_a_pop_allocate_nothing() {
    let (queue, lost) = queue(16);
    let ((), allocations) = allocations(|| {
        for round in 0..8_u64 {
            for n in 0..16 {
                assert!(push_or_lose(&queue, &lost, round * 16 + n));
            }
            assert!(
                !push_or_lose(&queue, &lost, 0),
                "a push past the capacity is refused"
            );
            for n in 0..16 {
                assert_eq!(queue.pop(), Some(round * 16 + n));
            }
        }
        lost.add(Losses::lost(3));
    });
    assert_eq!(allocations, 0);
}

/// A hook called from a thread of the operating system's that panics is contained: the call says it
/// did not return, and the next call of a hook that does not panic returns. Containing it allocates
/// nothing for the call that does not panic.
#[cfg(any(services_backend, winmm_backend))]
#[test]
fn a_hook_that_panics_is_contained() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let armed = Arc::new(AtomicBool::new(true));
    let notify = {
        let armed = Arc::clone(&armed);
        Notify::new(move || {
            assert!(!armed.load(Ordering::SeqCst), "the hook panics");
        })
    };
    assert!(!notify.call_contained(), "the panic did not unwind out");
    armed.store(false, Ordering::SeqCst);
    assert!(notify.call_contained());
    let ((), allocations) = allocations(|| {
        assert!(notify.call_contained());
    });
    assert_eq!(allocations, 0);
}

/// Reading bytes into packets and joining packets into messages allocate nothing once the reader
/// and the writer are made: the delivery path of a byte-stream input and the send path of its
/// output, whatever the bytes are (running status, a message split over reads, a long System
/// Exclusive message, one past the writer's capacity).
#[test]
fn packing_bytes_allocates_nothing() {
    use tutti_ump::Ump;

    let mut reader = Reader::new();
    let mut writer = Writer::new(32).expect("a writer");
    let long: Vec<u8> = std::iter::once(0xF0)
        .chain((1..=40).map(|byte| byte % 100 + 1))
        .chain(std::iter::once(0xF7))
        .collect();
    let packets = [
        Ump::masked([0x2090_3C64, 0, 0, 0]),
        Ump::masked([0x10F8_0000, 0, 0, 0]),
        Ump::masked([0x3016_0102, 0x0304_0506, 0, 0]),
        Ump::masked([0x3032_0708, 0, 0, 0]),
        Ump::masked([0, 0, 0, 0]),
    ];
    let mut read = 0_usize;
    let mut written = 0_usize;
    let ((), allocations) = allocations(|| {
        for _ in 0..16 {
            reader.push(&[0x90, 0x3C, 0x64, 0x3E, 0x40, 0xF8, 0xC3], |_| read += 1);
            reader.push(&[0x0A, 0xF0, 0x7E, 0x7F], |_| read += 1);
            reader.push(&[0x06, 0x01, 0xF7], |_| read += 1);
            reader.push(&long, |_| read += 1);
            reader.reset();
            for ump in packets {
                if !matches!(writer.push(ump), Wire::Nothing) {
                    written += 1;
                }
            }
            let _ = writer.dropped();
        }
    });
    assert_eq!(allocations, 0);
    assert!(read > 0 && written > 0, "the loop did the work it measured");
}
