use super::rig::*;
use std::sync::mpsc::channel;

use super::super::serve::read_result;
use super::*;

/// A zero-length UDP packet from another port reaches the endpoint; the link's own wake-up, which
/// a deadline set through `with_endpoint` sends, does not.
#[test]
fn a_zero_length_udp_packet_from_another_port_reaches_the_endpoint_but_the_wakes_do_not() {
    let mut echo = Probe::new();
    echo.echoes = true;
    let rig = Rig::new(echo, MAX_WAIT);
    let to = rig.link.local_addr().unwrap();
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    let other_addr = other.local_addr().unwrap();

    other.send_to(&[], to).unwrap();
    assert_eq!(rig.wait_for(session_reset_peer), other_addr);

    // The wake goes out inside `with_endpoint`, before the next UDP packet is sent, and loopback keeps their
    // order: were the wake fed to the endpoint, its event would come first.
    rig.link
        .with_endpoint(|probe, now| probe.due = Some(now))
        .unwrap();
    other.send_to(b"x", to).unwrap();
    assert_eq!(rig.wait_for(session_reset_peer), other_addr);
}

/// A UDP packet far past the largest Network MIDI 2.0 allows (M2-124 section 5.1.1), which any
/// sender can send, reaches the endpoint and does not end the link. Windows refuses to read one
/// into a buffer that cannot hold it; other systems cut the packet, so the buffer's size shows only
/// there.
#[test]
fn a_udp_packet_past_the_largest_does_not_end_the_link() {
    let mut echo = Probe::new();
    echo.echoes = true;
    let rig = Rig::new(echo, MAX_WAIT);
    let to = rig.link.local_addr().unwrap();
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    let other_addr = other.local_addr().unwrap();
    for udp_packet in [&[0; 8192][..], b"x"] {
        other.send_to(udp_packet, to).unwrap();
        assert_eq!(rig.wait_for(session_reset_peer), other_addr);
    }
    assert!(!rig.link.is_closed());
}

/// A deadline set while the thread waits a minute for a UDP packet wakes it: the thread turns at
/// the deadline, not at the end of the minute, so the event arrives within the hang guard. The
/// echo of a first UDP packet is what the test waits for before it sets the deadline, so the
/// thread has turned once and goes back to its read.
#[test]
fn a_deadline_set_while_the_thread_waits_a_minute_wakes_it() {
    let mut alarm = Probe::new();
    alarm.rings = true;
    alarm.echoes = true;
    let rig = Rig::new(alarm, A_MINUTE);
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other.send_to(b"x", rig.link.local_addr().unwrap()).unwrap();
    assert_eq!(
        rig.wait_for(session_reset_peer),
        other.local_addr().unwrap()
    );
    rig.link
        .with_endpoint(|probe, now| probe.due = Some(now + Duration::from_millis(30)))
        .unwrap();
    assert_eq!(rig.wait_for(session_reset_peer), RING.parse().unwrap());
}

/// Closing stops the thread and joins it, though it was in a read that lasts a minute: the close
/// wakes it. When `close` returns the link is closed, the thread has ended and let go of the
/// link's state, and a UDP packet that arrives afterwards raises no event and no hook call.
#[test]
fn close_stops_and_joins_the_thread() {
    let mut echo = Probe::new();
    echo.echoes = true;
    let rig = Rig::new(echo, A_MINUTE);
    assert!(!rig.link.is_closed());
    assert_eq!(Arc::strong_count(&rig.link.shared), 2, "the thread has one");
    rig.link.close();
    assert!(rig.link.is_closed());
    assert_eq!(
        Arc::strong_count(&rig.link.shared),
        1,
        "the thread has ended, so it has nothing"
    );
    let calls = rig.threads.lock().unwrap().len();
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other.send_to(b"x", rig.link.local_addr().unwrap()).unwrap();
    // The echo would answer the packet at once if a thread were left to read it.
    assert!(rig.link.next_event().is_none());
    assert_eq!(rig.threads.lock().unwrap().len(), calls);
    rig.link.close();
}

/// Dropping the link closes it: the thread is joined before `drop` returns.
#[test]
fn dropping_the_link_joins_the_thread() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    let shared = Arc::clone(&rig.link.shared);
    assert_eq!(Arc::strong_count(&shared), 3);
    drop(rig);
    assert_eq!(Arc::strong_count(&shared), 1);
    assert!(shared.lock().closed);
}

/// A thread that fails reports it: the link is closed, `error` returns the socket's error and
/// the hook is called. A zero read timeout is one the socket refuses.
#[test]
fn a_thread_that_fails_reports_its_error_and_calls_the_hook() {
    let (wake, woken) = channel();
    let notify = Notify(Arc::new(move || {
        let _ = wake.send(());
    }));
    let link = NetworkLink::with_socket(
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        Clock::new(),
        Probe::new(),
        Settings {
            waits: Waits {
                max: Duration::ZERO,
                min: Duration::ZERO,
            },
            scheduled_capacity: SCHEDULED,
            notify: Some(notify),
        },
    )
    .start()
    .unwrap();
    woken.recv_timeout(HANG_GUARD).expect("the hook is called");
    assert!(link.is_closed());
    let error = link.error().expect("the thread's error is reported");
    assert!(matches!(error, Error::Socket(e) if e.kind() == std::io::ErrorKind::InvalidInput));
    // Closing a link whose thread has failed returns at once.
    link.close();
}

/// A panic in the thread is contained: the link is closed, `error` returns `Panicked` (the same
/// each time) and the hook is called, and `close` still returns.
#[test]
fn a_panic_of_the_thread_is_contained_and_reported_as_panicked() {
    let rig = Rig::new(Probe::new(), MAX_WAIT);
    rig.link
        .with_endpoint(|probe, now| {
            probe.panics = true;
            probe.due = Some(now);
        })
        .unwrap();
    wait_until(|| rig.link.error().is_some());
    assert!(matches!(rig.link.error(), Some(Error::Panicked)));
    assert!(matches!(rig.link.error(), Some(Error::Panicked)));
    assert!(rig.link.is_closed());
    // The hook ran after the error was recorded.
    rig.woken();
    rig.link.close();
}

/// A panic in the application's hook is contained too: the thread ends the link as `Panicked`.
#[test]
fn a_panic_of_the_hook_ends_the_link_as_panicked() {
    let link = NetworkLink::with_socket(
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        Clock::new(),
        Probe::new(),
        Settings {
            waits: Waits {
                max: MAX_WAIT,
                min: MIN_WAIT,
            },
            scheduled_capacity: SCHEDULED,
            notify: Some(Notify(Arc::new(|| panic!("the hook panics")))),
        },
    )
    .start()
    .unwrap();
    link.with_endpoint(|probe, now| probe.due = Some(now))
        .unwrap();
    wait_until(|| link.error().is_some());
    assert!(matches!(link.error(), Some(Error::Panicked)));
    link.close();
}

/// A link whose thread did not fail reports no error.
#[test]
fn a_link_whose_thread_runs_reports_no_error() {
    let rig = Rig::new(Probe::new(), MAX_WAIT);
    assert!(rig.link.error().is_none());
}

/// A closed link still gives its endpoint what arrives: the thread keeps running to hear the Bye
/// Reply, and `close` returns only once the endpoint has no Session.
#[test]
fn a_closed_link_hears_its_peer_until_the_session_ends() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut endpoint = Probe::new();
    endpoint.echoes = true;
    endpoint.session = Some(peer.local_addr().unwrap());
    let rig = Rig::new(endpoint, MAX_WAIT);
    let to = rig.link.local_addr().unwrap();
    std::thread::scope(|scope| {
        // `close` waits for the Session to end, so it runs beside the test.
        let _release = ReleaseSession(&rig);
        let closer = scope.spawn(|| rig.link.close());
        wait_until(|| rig.link.is_closed());
        peer.send_to(b"x", to).unwrap();
        assert_eq!(rig.wait_for(session_reset_peer), peer.local_addr().unwrap());
        assert!(!closer.is_finished(), "a Session is still open");
        // `with_endpoint` refuses a closed link, so the test reaches the endpoint under the lock itself.
        rig.link.shared.lock().endpoint.session = None;
        closer.join().unwrap();
    });
    assert_eq!(Arc::strong_count(&rig.link.shared), 1);
}

/// A second `close` while the first waits for a Bye Reply waits for the same end: neither returns
/// before the Session is gone and the thread is joined.
#[test]
fn a_second_close_waits_for_the_thread_the_first_is_joining() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut endpoint = Probe::new();
    endpoint.session = Some(peer.local_addr().unwrap());
    let rig = Rig::new(endpoint, MAX_WAIT);
    let released = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let _release = ReleaseSession(&rig);
        let first = scope.spawn(|| rig.link.close());
        // The first call has taken the thread to join it.
        wait_until(|| {
            rig.link
                .thread
                .try_lock()
                .is_none_or(|thread| thread.is_none())
        });
        let second = scope.spawn(|| {
            rig.link.close();
            assert!(
                released.load(Ordering::SeqCst),
                "the second close returned while the Session was open"
            );
            assert_eq!(
                Arc::strong_count(&rig.link.shared),
                1,
                "the thread has ended"
            );
        });
        // The Session ends: the thread returns and both calls with it.
        released.store(true, Ordering::SeqCst);
        rig.link.shared.lock().endpoint.session = None;
        first.join().unwrap();
        second.join().unwrap();
    });
}

/// The reads that end a wait with no UDP packet: a timeout, a signal, and a reset that reports an
/// earlier send. Anything else ends the thread.
#[test]
fn a_read_that_is_cut_short_or_timed_out_gives_no_packet_and_any_other_error_ends_the_thread() {
    for kind in [
        io::ErrorKind::WouldBlock,
        io::ErrorKind::TimedOut,
        io::ErrorKind::Interrupted,
        io::ErrorKind::ConnectionReset,
    ] {
        assert!(
            matches!(read_result(Err(kind.into())), Ok(None)),
            "{kind:?}"
        );
    }
    for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::InvalidInput] {
        assert_eq!(read_result(Err(kind.into())).unwrap_err().kind(), kind);
    }
    let from = SocketAddr::from(([127, 0, 0, 1], 9));
    assert!(matches!(read_result(Ok((3, from))), Ok(Some((3, f))) if f == from));
}

/// `close` called from the `notify` hook, which runs on the link's thread, returns at once: the
/// thread cannot wait for itself. The link is then closed, and a `close` from another thread joins
/// the thread.
#[test]
fn close_from_the_notify_hook_returns_and_closes_the_link() {
    use std::sync::{Mutex as StdMutex, Weak};
    let slot: Arc<StdMutex<Weak<NetworkLink<Probe>>>> = Arc::new(StdMutex::new(Weak::new()));
    let (done, finished) = channel();
    let hook_slot = Arc::clone(&slot);
    let notify = Notify(Arc::new(move || {
        let link = hook_slot.lock().unwrap().upgrade();
        if let Some(link) = link {
            link.close();
            let _ = done.send(());
        }
    }));
    let mut echo = Probe::new();
    echo.echoes = true;
    let link = Arc::new(
        NetworkLink::with_socket(
            UdpSocket::bind("127.0.0.1:0").unwrap(),
            Clock::new(),
            echo,
            Settings {
                waits: Waits {
                    max: MAX_WAIT,
                    min: MIN_WAIT,
                },
                scheduled_capacity: SCHEDULED,
                notify: Some(notify),
            },
        )
        .start()
        .unwrap(),
    );
    *slot.lock().unwrap() = Arc::downgrade(&link);
    // A UDP packet makes the echoing probe raise an event, which calls the hook.
    UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .send_to(b"x", link.local_addr().unwrap())
        .unwrap();
    finished
        .recv_timeout(HANG_GUARD)
        .expect("the close in the hook did not return within the hang guard");
    assert!(link.is_closed());
    link.close();
}
