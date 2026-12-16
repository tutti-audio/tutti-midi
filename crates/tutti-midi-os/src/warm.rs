//! [`lock_once`]: the first lock of a mutex, taken where the mutex is made.

use tutti_rt_lock::Mutex;

/// Locks and unlocks `mutex` once.
///
/// On macOS std's `Mutex` is a `pthread_mutex_t` boxed on the heap at its first lock (std's
/// `sys::sync::mutex::pthread` initialises it through `OnceBox`), so the first `lock` of a mutex
/// allocates. A mutex on the path of a thread that must not allocate (the thread that delivers an
/// input, the thread that sends) is therefore locked once where it is made, on the control side, so
/// that no later lock allocates. On targets whose mutex needs no heap this does nothing of note.
pub(crate) fn lock_once<T>(mutex: &Mutex<T>) {
    drop(mutex.lock());
}
