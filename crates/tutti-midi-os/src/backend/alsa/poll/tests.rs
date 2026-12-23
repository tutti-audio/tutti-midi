use std::io::Write;
use std::os::unix::net::UnixStream;

use super::*;

/// Long enough to be a failure of the wait to end, not a race: only guards a hang.
const HANG_GUARD: Duration = Duration::from_secs(30);

fn ready_tokens(poller: &mut Poller, timeout: Option<Duration>) -> Vec<(u64, Readiness)> {
    poller.wait(timeout).unwrap().collect()
}

/// Hang-up and error are broken, ahead of readable; readable is ready; the worse of two readings
/// is the one that matters for a client with several descriptors.
#[test]
fn a_descriptor_is_broken_before_it_is_ready() {
    assert_eq!(Readiness::from_flags(EventFlags::empty()), Readiness::Idle);
    assert_eq!(Readiness::from_flags(EventFlags::IN), Readiness::Ready);
    assert_eq!(Readiness::from_flags(EventFlags::HUP), Readiness::Broken);
    assert_eq!(Readiness::from_flags(EventFlags::ERR), Readiness::Broken);
    assert_eq!(
        Readiness::from_flags(EventFlags::IN | EventFlags::HUP),
        Readiness::Broken
    );
    use Readiness::{Broken, Idle, Ready};
    assert_eq!(Idle.max(Idle), Idle);
    assert_eq!(Idle.max(Ready), Ready);
    assert_eq!(Ready.max(Broken), Broken);
    assert_eq!(Broken.max(Idle), Broken);
}

/// A timeout is whole seconds and the nanoseconds past them, saturating.
#[test]
fn a_timeout_is_seconds_and_nanoseconds() {
    let converted = timespec(Duration::new(3, 250));
    assert_eq!((converted.tv_sec, converted.tv_nsec), (3, 250));
    assert_eq!(timespec(Duration::MAX).tv_sec, i64::MAX);
}

/// Sockets stand in for the sequencer's descriptors and the wake socket, so the wait is tested
/// without the sequencer: nothing readable ends at the timeout, a readable one is reported as its
/// token and `Ready`, and a hung-up one as `Broken`; a descriptor removed is not reported.
#[test]
fn the_wait_reports_each_descriptor_under_its_token() {
    let mut poller = Poller::new().unwrap();
    let (mut wake_tx, wake_rx) = UnixStream::pair().unwrap();
    wake_rx.set_nonblocking(true).unwrap();
    let (mut seq_tx, seq_rx) = UnixStream::pair().unwrap();
    let (other_tx, other_rx) = UnixStream::pair().unwrap();
    poller.add(&wake_rx, WAKE).unwrap();
    poller.add(&seq_rx, FIRST_INPUT).unwrap();
    poller.add(&other_rx, FIRST_INPUT + 1).unwrap();

    assert!(ready_tokens(&mut poller, Some(Duration::from_millis(5))).is_empty());
    assert!(
        ready_tokens(&mut poller, Some(Duration::ZERO)).is_empty(),
        "a zero wait does not wait"
    );

    seq_tx.write_all(b"x").unwrap();
    assert_eq!(
        ready_tokens(&mut poller, Some(HANG_GUARD)),
        [(FIRST_INPUT, Readiness::Ready)]
    );
    poller.remove(&seq_rx);
    wake_tx.write_all(b"x").unwrap();
    assert_eq!(
        ready_tokens(&mut poller, Some(HANG_GUARD)),
        [(WAKE, Readiness::Ready)]
    );
    drain_wake(&wake_rx);

    drop(other_tx);
    assert_eq!(
        ready_tokens(&mut poller, Some(HANG_GUARD)),
        [(FIRST_INPUT + 1, Readiness::Broken)]
    );
}

/// A wake socket is read empty, whatever was written to it.
#[test]
fn the_wake_socket_is_drained() {
    let mut poller = Poller::new().unwrap();
    let (mut tx, rx) = UnixStream::pair().unwrap();
    rx.set_nonblocking(true).unwrap();
    poller.add(&rx, WAKE).unwrap();
    for _ in 0..100 {
        tx.write_all(&[1; 10]).unwrap();
    }
    drain_wake(&rx);
    assert!(ready_tokens(&mut poller, Some(Duration::from_millis(5))).is_empty());
}
