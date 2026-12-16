use super::rig::*;
use std::sync::mpsc::channel;

use super::super::serve::{only_byes_and_pings, read_result};
use super::*;

/// A zero-length UDP packet from another port reaches the endpoint; the link's own wake-up, which
/// a deadline set through `with` sends, does not.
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

    // The wake goes out inside `with`, before the next UDP packet is sent, and loopback keeps their
    // order: were the wake fed to the endpoint, its event would come first.
    rig.link.with(|probe, now| probe.due = Some(now)).unwrap();
    other.send_to(b"x", to).unwrap();
    assert_eq!(rig.wait_for(session_reset_peer), other_addr);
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
        .with(|probe, now| probe.due = Some(now + Duration::from_millis(30)))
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
    let link = NetworkLink::over(
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        Clock::new(),
        Probe::new(),
        Settings {
            waits: Waits {
                max: Duration::ZERO,
                min: Duration::ZERO,
            },
            scheduled_capacity: SCHEDULED,
            event_capacity: EVENTS,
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
        .with(|probe, now| {
            probe.panics = true;
            probe.due = Some(now);
        })
        .unwrap();
    until(|| rig.link.error().is_some());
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
    let link = NetworkLink::over(
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        Clock::new(),
        Probe::new(),
        Settings {
            waits: Waits {
                max: MAX_WAIT,
                min: MIN_WAIT,
            },
            scheduled_capacity: SCHEDULED,
            event_capacity: EVENTS,
            notify: Some(Notify(Arc::new(|| panic!("the hook panics")))),
        },
    )
    .start()
    .unwrap();
    link.with(|probe, now| probe.due = Some(now)).unwrap();
    until(|| link.error().is_some());
    assert!(matches!(link.error(), Some(Error::Panicked)));
    link.close();
}

/// A link whose thread did not fail reports no error.
#[test]
fn a_link_whose_thread_runs_reports_no_error() {
    let rig = Rig::new(Probe::new(), MAX_WAIT);
    assert!(rig.link.error().is_none());
}

/// A closed link takes no UDP packet from a peer it has no Session with, and takes those of the
/// peer it has one with: the thread keeps running to hear the Bye Reply, and `close` returns only
/// once the endpoint has no Session.
#[test]
fn a_closed_link_hears_only_the_peer_it_has_a_session_with() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let stranger = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut endpoint = Probe::new();
    endpoint.echoes = true;
    endpoint.session = Some(peer.local_addr().unwrap());
    let rig = Rig::new(endpoint, MAX_WAIT);
    let to = rig.link.local_addr().unwrap();
    std::thread::scope(|scope| {
        // `close` waits for the Session to end, so it runs beside the test.
        let _release = ReleaseSession(&rig);
        let closer = scope.spawn(|| rig.link.close());
        until(|| rig.link.is_closed());
        // The stranger's UDP packet is sent first, and loopback keeps the order: were it fed to
        // the endpoint, its event would come first.
        stranger.send_to(b"x", to).unwrap();
        peer.send_to(b"x", to).unwrap();
        assert_eq!(rig.wait_for(session_reset_peer), peer.local_addr().unwrap());
        assert!(!closer.is_finished(), "a Session is still open");
        // `with` refuses a closed link, so the test reaches the endpoint under the lock itself.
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
        until(|| {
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

/// A closed link feeds a Bye or a Ping from a sender it has no Session with to its endpoint, which
/// answers them (M2-124 6.16, 8), and drops every other UDP packet from that sender.
#[test]
fn a_closed_link_hears_a_bye_and_a_ping_from_a_stranger_but_not_an_invitation() {
    const INVITATION: &[u8] = b"MIDI\x01\x00\x00\x00";
    const BYE: &[u8] = b"MIDI\xF0\x00\x00\x00";
    const PING: &[u8] = b"MIDI\x20\x01\x00\x00\x00\x00\x00\x01";
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let stranger = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut endpoint = Probe::new();
    endpoint.echoes = true;
    endpoint.session = Some(peer.local_addr().unwrap());
    let rig = Rig::new(endpoint, MAX_WAIT);
    let to = rig.link.local_addr().unwrap();
    std::thread::scope(|scope| {
        let _release = ReleaseSession(&rig);
        let closer = scope.spawn(|| rig.link.close());
        until(|| rig.link.is_closed());
        // Loopback keeps the order of one socket's UDP packets.
        for udp_packet in [INVITATION, BYE, [BYE, &PING[4..]].concat().as_slice(), PING] {
            stranger.send_to(udp_packet, to).unwrap();
        }
        // A Bye and a Ping in one UDP packet with an Invitation is dropped whole.
        stranger
            .send_to(&[BYE, &INVITATION[4..]].concat(), to)
            .unwrap();
        peer.send_to(b"x", to).unwrap();
        let mut heard = 0;
        loop {
            let from = rig.wait_for(session_reset_peer);
            if from == peer.local_addr().unwrap() {
                break;
            }
            assert_eq!(from, stranger.local_addr().unwrap());
            heard += 1;
        }
        assert_eq!(heard, 3, "the Bye, the Bye with a Ping and the Ping");
        rig.link.shared.lock().endpoint.session = None;
        closer.join().unwrap();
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

#[test]
fn only_a_udp_packet_of_byes_and_pings_is_fed_to_a_closed_link_s_endpoint() {
    let bye = [0xF0, 0, 0, 0];
    let ping = [0x20, 1, 0, 0, 0, 0, 0, 7];
    let invitation = [0x01, 0, 0, 0];
    let packet = |commands: &[&[u8]]| [b"MIDI".as_slice(), &commands.concat()].concat();
    assert!(only_byes_and_pings(&packet(&[&bye])));
    assert!(only_byes_and_pings(&packet(&[&ping, &bye, &ping])));
    assert!(!only_byes_and_pings(&packet(&[&bye, &invitation])));
    assert!(!only_byes_and_pings(&packet(&[&invitation])));
    assert!(!only_byes_and_pings(b"MIDI"), "no Command");
    assert!(!only_byes_and_pings(b"x"), "no signature");
    assert!(
        !only_byes_and_pings(b"MIDI\x20\x02\x00\x00"),
        "a Command cut short"
    );
    assert!(!only_byes_and_pings(&[]));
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
        NetworkLink::over(
            UdpSocket::bind("127.0.0.1:0").unwrap(),
            Clock::new(),
            echo,
            Settings {
                waits: Waits {
                    max: MAX_WAIT,
                    min: MIN_WAIT,
                },
                scheduled_capacity: SCHEDULED,
                event_capacity: EVENTS,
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
