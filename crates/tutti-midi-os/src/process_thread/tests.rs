use std::io;

use super::ProcessThread;
use crate::Error;

/// A refused thread is the caller's error, and the next call starts it; once started, no call
/// starts another.
#[test]
fn a_refused_thread_is_reported_and_started_by_the_next_call() {
    let thread = ProcessThread::new();
    let mut spawns = 0;
    let refused = thread.start(|| {
        spawns += 1;
        Err::<(), _>(io::ErrorKind::WouldBlock.into())
    });
    assert!(matches!(
        refused,
        Err(Error::Thread(cause)) if cause.kind() == io::ErrorKind::WouldBlock
    ));
    for _ in 0..2 {
        thread
            .start(|| {
                spawns += 1;
                Ok(())
            })
            .unwrap();
    }
    assert_eq!(spawns, 2, "the refused one and the one that started");
}
