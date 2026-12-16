//! The one way the crate's threads are joined.

/// Joins `thread`, unless this is the thread itself (a link or a browser closed from inside its
/// own [`notify`](crate::Builder::notify) hook), which cannot wait for its own end. A panic of the
/// thread is not the caller's to report.
pub(crate) fn join_unless_current(thread: std::thread::JoinHandle<()>) {
    if thread.thread().id() != std::thread::current().id() {
        let _ = thread.join();
    }
}
