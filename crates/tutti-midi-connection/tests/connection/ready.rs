//! Waiting for the list of ports: `Ports::ready`.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::Error;
use tutti_midi_connection::{InputConfig, PortsReady};

use crate::HANG_GUARD;
use crate::system::{FaultySystem, keyboard};

/// A waker that counts how often it is woken.
#[derive(Default)]
struct Woken(AtomicUsize);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Woken {
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

fn poll(ready: &mut PortsReady, woken: &Arc<Woken>) -> Poll<Result<(), Error>> {
    let waker = Waker::from(Arc::clone(woken));
    Pin::new(ready).poll(&mut Context::from_waker(&waker))
}

#[test]
fn ports_listed_before_the_first_poll_are_ready_at_once() {
    fn takes_any_executor(_: &(impl Future + Send + 'static)) {}
    let system = FaultySystem::default();
    let ports = system.open();
    system.list(&[keyboard(1, "Piano")]);
    ports.ready().recv_timeout(HANG_GUARD).unwrap();
    let mut ready = ports.ready();
    takes_any_executor(&ready);
    let woken = Arc::default();
    assert!(matches!(poll(&mut ready, &woken), Poll::Ready(Ok(()))));
    assert!(matches!(ready.recv(), Ok(())));
}

#[test]
fn all_who_wait_are_woken() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (mut first, mut second) = (ports.ready(), ports.ready());
    let (first_woken, second_woken) = (Arc::default(), Arc::default());
    assert!(poll(&mut first, &first_woken).is_pending());
    assert!(poll(&mut second, &second_woken).is_pending());
    system.list(&[keyboard(1, "Piano")]);
    second.recv_timeout(HANG_GUARD).unwrap();
    // The wakers are woken after those who block.
    crate::wait_until(|| first_woken.count() == 1 && second_woken.count() == 1);
    assert!(matches!(
        poll(&mut first, &first_woken),
        Poll::Ready(Ok(()))
    ));
    assert!(matches!(
        poll(&mut second, &second_woken),
        Poll::Ready(Ok(()))
    ));
}

#[test]
fn only_the_waker_given_last_is_woken() {
    let system = FaultySystem::default();
    let ports = system.open();
    let mut ready = ports.ready();
    let (old, new): (Arc<Woken>, Arc<Woken>) = Default::default();
    assert!(poll(&mut ready, &old).is_pending());
    assert!(poll(&mut ready, &new).is_pending());
    assert_eq!(Arc::strong_count(&old), 1, "the old waker is dropped");
    system.list(&[keyboard(1, "Piano")]);
    crate::wait_until(|| new.count() == 1);
    assert_eq!(old.count(), 0);
}

#[test]
fn a_future_that_is_dropped_leaves_no_waker() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (mut dropped, mut kept) = (ports.ready(), ports.ready());
    let (dropped_woken, kept_woken): (Arc<Woken>, Arc<Woken>) = Default::default();
    assert!(poll(&mut dropped, &dropped_woken).is_pending());
    assert!(poll(&mut kept, &kept_woken).is_pending());
    drop(dropped);
    assert_eq!(Arc::strong_count(&dropped_woken), 1);
    system.list(&[keyboard(1, "Piano")]);
    crate::wait_until(|| kept_woken.count() == 1);
    assert_eq!(dropped_woken.count(), 0);
}

#[test]
fn a_failure_of_the_system_ends_the_wait() {
    let system = FaultySystem::default();
    let ports = system.open();
    let mut ready = ports.ready();
    let woken = Arc::default();
    assert!(poll(&mut ready, &woken).is_pending());
    system.fail(Error::PermissionDenied);
    let error = ready.recv_timeout(HANG_GUARD);
    assert!(matches!(error, Err(Error::PermissionDenied)));
    crate::wait_until(|| woken.count() == 1);
    let polled = poll(&mut ready, &woken);
    assert!(matches!(polled, Poll::Ready(Err(Error::PermissionDenied))));
}

#[test]
fn closing_the_ports_ends_the_wait() {
    let system = FaultySystem::default();
    let ports = system.open();
    let mut ready = ports.ready();
    let woken = Arc::default();
    assert!(poll(&mut ready, &woken).is_pending());
    // A connection keeps the ports open, and what waits does not.
    let connection = ports.connect_input(InputConfig::default(), |_| {});
    drop(ports);
    let short = ready.recv_timeout(Duration::from_millis(1));
    assert!(matches!(short, Err(Error::TimedOut { .. })));
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| ready.recv_timeout(Duration::from_secs(5)));
        drop(connection);
        assert!(matches!(waiting.join().unwrap(), Err(Error::Closed)));
    });
    assert_eq!(woken.count(), 1);
    assert!(matches!(
        poll(&mut ready, &woken),
        Poll::Ready(Err(Error::Closed))
    ));
}

/// The thread of the ports is busy opening one that takes long, and the failure is told all the
/// same: no one is told that the ports are listed after `Ports::error` says they are not.
#[test]
fn a_failure_is_told_while_a_port_is_being_opened() {
    let system = FaultySystem::default();
    let ports = system.open();
    system.list(&[keyboard(1, "Piano")]);
    ports.ready().recv_timeout(HANG_GUARD).unwrap();
    system.set_open_delay(Duration::from_secs(2));
    let _connection = ports.connect_input(InputConfig::default(), |_| {});
    std::thread::sleep(Duration::from_millis(200));
    system.fail(Error::PermissionDenied);
    assert!(ports.error().is_some());
    let polled = poll(&mut ports.ready(), &Arc::default());
    assert!(matches!(polled, Poll::Ready(Err(Error::PermissionDenied))));
}

#[test]
fn a_waker_that_panics_does_not_keep_the_next_from_being_woken() {
    struct Panicking;

    impl Wake for Panicking {
        fn wake(self: Arc<Self>) {
            panic!("a waker of the test");
        }
    }

    let system = FaultySystem::default();
    let ports = system.open();
    let (mut first, mut second) = (ports.ready(), ports.ready());
    let panicking = Waker::from(Arc::new(Panicking));
    let polled = Pin::new(&mut first).poll(&mut Context::from_waker(&panicking));
    assert!(polled.is_pending());
    let woken = Arc::default();
    assert!(poll(&mut second, &woken).is_pending());
    system.list(&[keyboard(1, "Piano")]);
    crate::wait_until(|| woken.count() == 1);
    assert!(ports.error().is_none());
}
