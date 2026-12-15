use std::io::Write;
use std::os::unix::net::UnixStream;

use super::*;

/// A pair of sockets whose far end is `OwnedFd`, as a sequencer's descriptor is.
fn pair() -> (UnixStream, OwnedFd) {
    let (near, far) = UnixStream::pair().unwrap();
    (near, OwnedFd::from(far))
}

/// Long enough to be a failure of the wait to end, not a race: only guards a hang.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// Errors only end a drain when they come in a row.
#[test]
fn scattered_errors_do_not_end_a_drain_but_a_run_of_them_does() {
    let mut errors = ErrorRun::default();
    for _ in 0..100 {
        assert!(!errors.failed());
        errors.read();
    }
    for _ in 0..MAX_DRAIN_ERRORS - 1 {
        assert!(!errors.failed());
    }
    assert!(errors.failed(), "the {MAX_DRAIN_ERRORS}th in a row ends it");
}

/// Hang-up, error and invalid descriptor are broken, ahead of readable; readable is ready.
#[test]
fn a_descriptor_is_broken_before_it_is_ready() {
    assert_eq!(classify(PollFlags::empty()), Readiness::Idle);
    assert_eq!(classify(PollFlags::IN), Readiness::Ready);
    assert_eq!(classify(PollFlags::HUP), Readiness::Broken);
    assert_eq!(classify(PollFlags::ERR), Readiness::Broken);
    assert_eq!(classify(PollFlags::NVAL), Readiness::Broken);
    assert_eq!(classify(PollFlags::IN | PollFlags::HUP), Readiness::Broken);
}

/// A client with several descriptors is as bad as its worst.
#[test]
fn a_group_is_as_bad_as_its_worst_descriptor() {
    use Readiness::{Broken, Idle, Ready};
    assert_eq!(worse(Idle, Idle), Idle);
    assert_eq!(worse(Idle, Ready), Ready);
    assert_eq!(worse(Ready, Broken), Broken);
    assert_eq!(worse(Broken, Idle), Broken);
}

/// A timeout is whole seconds and the nanoseconds past them, saturating.
#[test]
fn a_timeout_is_seconds_and_nanoseconds() {
    let t = timespec(Duration::new(3, 250));
    assert_eq!((t.tv_sec, t.tv_nsec), (3, 250));
    assert_eq!(timespec(Duration::MAX).tv_sec, i64::MAX);
}

/// Two sockets stand in for a sequencer's descriptor and the wake socket, so the wait is tested
/// without the sequencer: nothing readable ends at the timeout, a readable one is `Ready`, a
/// hung-up one is `Broken`, and the wake socket is `woken` whatever the groups say.
#[test]
fn the_wait_reports_wake_input_and_hang_up() {
    let (mut wake_tx, wake_rx) = UnixStream::pair().unwrap();
    wake_rx.set_nonblocking(true).unwrap();
    let (mut seq_tx, seq_rx) = pair();
    let (other_tx, other_rx) = pair();
    let groups = [
        std::slice::from_ref(&seq_rx),
        std::slice::from_ref(&other_rx),
    ];

    let idle = wait(&wake_rx, &groups, Some(Duration::from_millis(5))).unwrap();
    assert!(!idle.woken);
    assert_eq!(idle.groups, [Readiness::Idle, Readiness::Idle]);

    seq_tx.write_all(b"x").unwrap();
    let ready = wait(&wake_rx, &groups, Some(HANG_GUARD)).unwrap();
    assert_eq!(ready.groups, [Readiness::Ready, Readiness::Idle]);

    wake_tx.write_all(b"x").unwrap();
    let woken = wait(&wake_rx, &groups, Some(HANG_GUARD)).unwrap();
    assert!(woken.woken);

    drain_wake(&wake_rx);
    drop(other_tx);
    let broken = wait(&wake_rx, &groups, Some(HANG_GUARD)).unwrap();
    assert!(!broken.woken);
    assert_eq!(broken.groups[1], Readiness::Broken);
}

/// A wake socket is read empty, whatever was written to it.
#[test]
fn the_wake_socket_is_drained() {
    let (mut tx, rx) = UnixStream::pair().unwrap();
    rx.set_nonblocking(true).unwrap();
    for _ in 0..100 {
        tx.write_all(&[1; 10]).unwrap();
    }
    drain_wake(&rx);
    let quiet = wait(&rx, &[], Some(Duration::from_millis(5))).unwrap();
    assert!(!quiet.woken);
}
