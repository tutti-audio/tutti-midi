//! The queue between the thread that delivers and the reader: order, capacity, losses, and that a
//! delivery never allocates once the queue is made.
//!
//! The queue is private to the crate; this binary compiles its source file, so what it tests is the
//! code the crate ships. Its own binary, because the counting allocator is global.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use tutti_ump::tutti_units::Losses;

#[path = "../../src/queue.rs"]
mod queue;

use queue::{Notify, Queue};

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

/// Items leave in the order they came, across swaps of the inbox and outbox.
#[test]
fn items_leave_oldest_first() {
    let queue = Queue::new(8);
    for n in 0..3 {
        assert!(queue.push(n));
    }
    assert_eq!(queue.pop(), Some(0));
    // A push between pops lands behind what the outbox still holds.
    assert!(queue.push(3));
    assert_eq!(
        std::iter::from_fn(|| queue.pop()).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(queue.pop(), None);
}

/// The capacity counts both halves: a queue with items in its outbox is as full as one with them
/// in its inbox.
#[test]
fn the_capacity_bounds_the_whole_queue() {
    let queue = Queue::new(3);
    assert!(queue.push(1));
    assert!(queue.push(2));
    assert_eq!(queue.pop(), Some(1), "one item left in the outbox");
    assert!(queue.push(3));
    assert!(queue.push(4));
    assert!(!queue.push(5), "three held");
    assert_eq!(queue.losses(), Losses::lost(1));
    assert_eq!(
        std::iter::from_fn(|| queue.pop()).collect::<Vec<_>>(),
        [2, 3, 4]
    );
}

/// A loss is counted once, where it happens, and is not reset by a read.
#[test]
fn a_loss_is_counted_once_and_kept() {
    let queue = Queue::new(1);
    assert!(queue.push('a'));
    assert!(!queue.push('b'));
    assert!(!queue.push('c'));
    assert_eq!(queue.losses(), Losses::lost(2));
    assert_eq!(queue.pop(), Some('a'));
    assert_eq!(queue.losses(), Losses::lost(2));
    queue.lose(3);
    assert_eq!(queue.losses(), Losses::lost(5));
}

/// An empty queue answers at once.
#[test]
fn an_empty_queue_answers_none() {
    let queue: Queue<u8> = Queue::new(2);
    assert_eq!(queue.pop(), None);
    assert_eq!(queue.losses(), Losses::ZERO);
}

/// The hook is called when asked and with no lock of the queue held: it can push and pop.
#[test]
fn the_hook_may_use_the_queue() {
    let queue = Arc::new(Queue::new(4));
    let seen = Arc::new(AtomicUsize::new(0));
    let notify = {
        let queue = Arc::clone(&queue);
        let seen = Arc::clone(&seen);
        Notify::new(move || {
            // Would deadlock if the caller held the queue's lock.
            while queue.pop().is_some() {
                seen.fetch_add(1, Ordering::SeqCst);
            }
            queue.push(99);
        })
    };
    assert!(queue.push(1));
    assert!(queue.push(2));
    notify.call();
    assert_eq!(seen.load(Ordering::SeqCst), 2);
    assert_eq!(queue.pop(), Some(99));
}

/// A producer and a reader on two threads: every item the queue kept arrives once, in order, and
/// every item it refused is counted. The counts are fixed; nothing is timed.
#[test]
fn a_producer_and_a_reader_lose_nothing_they_were_not_told_of() {
    const SENT: u32 = 20_000;
    let queue = Arc::new(Queue::new(64));
    let done = Arc::new(AtomicBool::new(false));
    let producer = {
        let queue = Arc::clone(&queue);
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            let mut refused = 0_u64;
            for n in 0..SENT {
                if !queue.push(n) {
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
    assert_eq!(refused, queue.losses().lost);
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
    let queue = Queue::new(16);
    let ((), allocations) = allocations(|| {
        for round in 0..8_u64 {
            for n in 0..16 {
                assert!(queue.push(round * 16 + n));
            }
            assert!(!queue.push(0), "a push past the capacity is refused");
            for n in 0..16 {
                assert_eq!(queue.pop(), Some(round * 16 + n));
            }
        }
        queue.lose(3);
    });
    assert_eq!(allocations, 0);
}
