//! An allocator that aborts a test which allocates or frees inside an audio block.
//!
//! A binary names the static, because a `#[global_allocator]` must stay in the binary it checks:
//!
//! ```ignore
//! #[global_allocator]
//! static ALLOC: rt_alloc::RtAllocCheck = rt_alloc::RtAllocCheck;
//! ```
//!
//! A test runs the call under test through [`in_block`], after building and warming up its state
//! outside it. A refusal writes the thread's name (the test's, under the harness) to stderr and
//! aborts the process: a panic cannot leave an allocator.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::Write;
use tutti_rt_scope::RtScope;

thread_local! {
    static REPORTING: Cell<bool> = const { Cell::new(false) };
}

/// Refuses the call when this thread is inside an audio block.
fn check(what: &str, layout: Layout) {
    // `try_with`: a call during thread teardown finds no slot, and is let through.
    let reporting = REPORTING.try_with(Cell::get).unwrap_or(true);
    if reporting || !RtScope::is_inside() || std::thread::panicking() {
        return;
    }
    let _ = REPORTING.try_with(|r| r.set(true));
    let thread = std::thread::current();
    let mut err = std::io::stderr().lock();
    let _ = writeln!(
        err,
        "{what} of {} bytes inside an audio block (thread {:?})",
        layout.size(),
        thread.name().unwrap_or("<unnamed>"),
    );
    let _ = err.flush();
    std::process::abort();
}

/// The system allocator, aborting on an allocation or a free inside an [`RtScope`].
#[derive(Debug)]
pub(crate) struct RtAllocCheck;

// SAFETY: every method forwards to `System` unchanged; the check is the only addition.
// `realloc` and `alloc_zeroed` are the trait's defaults over `alloc` and `dealloc`, so they are
// checked too.
unsafe impl GlobalAlloc for RtAllocCheck {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        check("allocation", layout);
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        check("free", layout);
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// Runs `body` as an audio block: any allocation or free inside it aborts the test.
pub(crate) fn in_block<R>(body: impl FnOnce() -> R) -> R {
    let _block = RtScope::enter();
    body()
}
