//! Runs a future to its output on the calling thread, within a hang guard.

use std::future::{Future, IntoFuture};
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::Duration;

use web_time::Instant;

/// Wakes the thread that waits on the future.
struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Polls `future` (or what it turns into) on this thread until it resolves, parking between
/// polls: the future's waker ends the park. Gives up after `hang_guard` and returns `None`: a
/// guard against a future nothing wakes, never a speed assertion, so pass a long one and
/// expect `Some`.
pub(crate) fn block_on_within<F: IntoFuture>(
    future: F,
    hang_guard: Duration,
) -> Option<<F::IntoFuture as Future>::Output> {
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future.into_future());
    let end = Instant::now() + hang_guard;
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return Some(output);
        }
        let left = end.checked_duration_since(Instant::now())?;
        thread::park_timeout(left);
    }
}
