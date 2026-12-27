//! The delivery path allocates nothing once it is built: a full queue counts what it refuses and
//! never waits or allocates, through the crate's public sink and handle; and the same of the
//! packing of MIDI 1.0 bytes into UMP and back that a byte-stream backend does on its way to the
//! queue.
//!
//! The reader is private to the crate; this binary compiles its source file, so what it tests is
//! the code the crate ships. Its own binary, because the counting allocator is global.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

#[path = "../../src/midi1/bytes.rs"]
#[expect(
    dead_code,
    reason = "the file is the crate's own, of which this binary tests a part"
)]
mod bytes;

use bytes::Reader;
use tutti_ump::byte_stream::{Wire, Writer};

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

/// The input and its sink, through the crate's public handles. A browser's MIDI objects cannot
/// cross threads, so a backend of the web is not `Send`: the case is for the other targets.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod through_the_sink {
    use std::sync::{Arc, Mutex};

    use tutti_midi_os::custom::{
        ClientInterface, Context, InputHandle, InputInterface, InputSink, Listing, OpenInput,
        OpenOutput, OutputHandle,
    };
    use tutti_midi_os::tutti_ump::tutti_units::Losses;
    use tutti_midi_os::tutti_ump::{Instant, Ump};
    use tutti_midi_os::{Arrival, Builder, Error, OsPortIdentity, Port, PortDirection, PortId};

    use super::allocations;

    /// A backend whose one input hands its sink to the test.
    #[derive(Debug)]
    struct Tap(Arc<Mutex<Option<InputSink>>>);

    #[derive(Debug)]
    struct Open;

    impl InputInterface for Open {
        fn close(&self) -> Result<(), Error> {
            Ok(())
        }
    }

    impl ClientInterface for Tap {
        fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
            let OpenInput { sink, .. } = request;
            *self.0.lock().unwrap() = Some(sink);
            Ok(Open.into())
        }

        fn open_output(&self, _: OpenOutput<'_>) -> Result<OutputHandle, Error> {
            Err(Error::Unsupported("an output"))
        }
    }

    /// An input's queue past its capacity counts each arrival it refuses, keeps the ones it holds,
    /// and allocates nothing on either side: the push of the delivering thread and the read of the
    /// application.
    #[test]
    fn a_full_queue_counts_what_it_refuses_and_allocates_nothing() {
        const CAPACITY: usize = 16;
        const PUSHED: usize = 64;
        let shared = Arc::new(Mutex::new(None));
        let client = Builder::new()
            .event_capacity(CAPACITY)
            .custom({
                let shared = Arc::clone(&shared);
                move |context: Context| {
                    context.list(Listing::new(vec![Port::new(
                        PortId::from(1),
                        OsPortIdentity::Other("tap".to_owned()),
                        "Tap",
                        PortDirection::Input,
                    )]));
                    Ok(Tap(shared))
                }
            })
            .open()
            .expect("a client");
        let input = client.open_input(PortId::from(1)).expect("an input");
        let sink = shared.lock().unwrap().clone().expect("the input's sink");
        let note = Ump::masked([0x2090_3C64, 0, 0, 0]);
        for round in 0..4_u64 {
            let ((), pushing) = allocations(|| {
                for _ in 0..PUSHED {
                    sink.push(Arrival::new(note, Instant::from_micros(0)));
                }
            });
            assert_eq!(pushing, 0, "a push allocated in round {round}");
            let (taken, reading) =
                allocations(|| std::iter::from_fn(|| input.next_event()).count());
            assert_eq!(reading, 0, "a read allocated in round {round}");
            assert_eq!(taken, CAPACITY, "the queue holds its capacity");
            assert_eq!(
                input.losses(),
                Losses::lost((round + 1) * (PUSHED - CAPACITY) as u64),
                "each refused arrival is counted once, and the count is never reset"
            );
        }
    }
}

/// Reading bytes into packets and joining packets into messages allocate nothing once the reader
/// and the writer are made: the delivery path of a byte-stream input and the send path of its
/// output, whatever the bytes are (running status, a message split over reads, a long System
/// Exclusive message, one past the writer's capacity).
#[test]
fn packing_bytes_allocates_nothing() {
    use tutti_ump::Ump;

    let mut reader = Reader::new();
    let mut writer = Writer::new(32);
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
                if !matches!(writer.push(ump).wire, Wire::Nothing) {
                    written += 1;
                }
            }
            let _ = writer.losses();
        }
    });
    assert_eq!(allocations, 0);
    assert!(read > 0 && written > 0, "the loop did the work it measured");
}
