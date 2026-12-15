use std::net::UdpSocket;
use std::sync::mpsc::{Receiver, TrySendError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tutti_network_midi::Event;
use tutti_ump::Instant;
use tutti_ump::Ump;
use tutti_units::Losses;

use super::{EVENTS, Probe, RING, SCHEDULED};
use crate::udp::{Clock, Figures, Notify, Waits};
use crate::{Error, NetworkLink};

/// The longest the test threads block in one read.
const LONGEST_WAIT: Duration = Duration::from_millis(100);

/// The shortest the test threads block in one read.
const SHORTEST_WAIT: Duration = Duration::from_millis(1);

/// A hang guard: a wait that ends in time never reaches it.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// A wait so long that a thread still in it after the guard of a test was never woken.
const A_MINUTE: Duration = Duration::from_secs(60);

/// A link over a [`Probe`] with its thread running, and the channel its `notify` hook signals.
struct Rig {
    link: NetworkLink<Probe>,
    /// One token for each call of the hook.
    woken: Receiver<()>,
    /// The name of the thread each call of the hook ran on.
    threads: Arc<Mutex<Vec<Option<String>>>>,
}

impl Rig {
    /// Binds a link over `endpoint` on loopback and starts its thread.
    fn new(endpoint: Probe, longest_wait: Duration) -> Self {
        let (wake, woken) = channel();
        let threads = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&threads);
        let notify = Notify(Arc::new(move || {
            seen.lock()
                .unwrap()
                .push(std::thread::current().name().map(str::to_owned));
            let _ = wake.send(());
        }));
        let link = NetworkLink::over(
            UdpSocket::bind("127.0.0.1:0").unwrap(),
            Clock::new(),
            endpoint,
            Figures {
                waits: Waits {
                    longest: longest_wait,
                    shortest: SHORTEST_WAIT,
                },
                scheduled_capacity: SCHEDULED,
                event_capacity: EVENTS,
                notify: Some(notify),
            },
        )
        .start()
        .unwrap();
        Self {
            link,
            woken,
            threads,
        }
    }

    /// Waits for the next call of the hook within the hang guard.
    fn woken(&self) {
        self.woken
            .recv_timeout(HANG_GUARD)
            .expect("no wake-up within the hang guard");
    }

    /// The next event that `want` takes, skipping the others: it reads what is queued, then
    /// waits for the hook, and never sleeps.
    fn wait_for<T>(&self, mut want: impl FnMut(&Event) -> Option<T>) -> T {
        loop {
            while let Some(arrival) = self.link.next_event() {
                if let Some(found) = want(&arrival.event) {
                    return found;
                }
            }
            self.woken();
        }
    }
}

/// Waits, with the hang guard, until `done` holds, yielding between looks.
fn until(mut done: impl FnMut() -> bool) {
    let end = web_time::Instant::now() + HANG_GUARD;
    while !done() {
        assert!(
            web_time::Instant::now() < end,
            "no change within the hang guard"
        );
        std::thread::yield_now();
    }
}

fn session_reset_peer(event: &Event) -> Option<std::net::SocketAddr> {
    match event {
        Event::SessionReset { peer } => Some(*peer),
        _ => None,
    }
}

/// An event raised by a call is stamped with the time that call read, which is the `now` its
/// closure was given; events of one call share it and a later call's are not earlier.
#[test]
fn an_event_arrives_with_the_time_of_the_call_that_raised_it() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    let first = rig
        .link
        .with(|probe, now| {
            probe.raise(2);
            now
        })
        .unwrap();
    let second = rig
        .link
        .with(|probe, now| {
            probe.raise(1);
            now
        })
        .unwrap();
    let times: Vec<Instant> = std::iter::from_fn(|| rig.link.next_event())
        .map(|arrival| arrival.at)
        .collect();
    assert_eq!(times, [first, first, second]);
    assert!(first <= second);
}

/// An event a timer raises on the thread is stamped with the turn's reading, not before its
/// deadline and not after the link's clock when the hook is called.
#[test]
fn an_event_a_timer_raises_arrives_with_the_time_of_the_turn() {
    let mut alarm = Probe::new();
    alarm.rings = true;
    let rig = Rig::new(alarm, A_MINUTE);
    let due = rig.link.now() + Duration::from_millis(10);
    rig.link.with(|probe, _| probe.due = Some(due)).unwrap();
    rig.woken();
    let arrival = rig.link.next_event().expect("the timer raised an event");
    assert!(
        arrival.at >= due,
        "the turn that fired the timer is not early"
    );
    assert!(arrival.at <= rig.link.now());
}

/// A data event of the probe, named by the port of its peer.
fn data(port: u16) -> Event {
    Event::SessionReset {
        peer: ([127, 0, 0, 1], port).into(),
    }
}

/// An event of a Session's life of the probe, named by the port of its peer.
fn closed(port: u16) -> Event {
    Event::Closed {
        peer: ([127, 0, 0, 1], port).into(),
        ended_by: tutti_network_midi::session::EndedBy::Local,
        reason: tutti_ump::reserved::MaybeReserved::from(
            tutti_network_midi::bye::Reason::PowerDown,
        ),
    }
}

/// The ports of the events `link` returns, with their times.
fn read_all(link: &NetworkLink<Probe>) -> Vec<(u16, Instant)> {
    std::iter::from_fn(|| link.next_event())
        .map(|arrival| match arrival.event {
            Event::SessionReset { peer } | Event::Closed { peer, .. } => (peer.port(), arrival.at),
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

/// The queue is the link's one bounded queue (`EVENTS` entries): every event is stamped with the
/// reading of the call that took it from the endpoint, a data event that finds it full is
/// refused (`lost`), an event of a Session's life evicts the oldest data event (`evicted`), order
/// is kept, and `losses` adds the endpoint's own count.
/// Supersedes the earlier test that the link adds no cap of its own: the link has the cap now.
#[test]
fn a_full_queue_stamps_each_event_with_its_read_keeps_lifecycle_and_counts_the_losses() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    let first = rig
        .link
        .with(|probe, now| {
            for event in [data(1), data(2), data(3), closed(4)] {
                probe.push_event(event);
            }
            probe.lost = 7;
            now
        })
        .unwrap();
    assert_eq!(rig.link.losses(), Losses::lost(7), "nothing is dropped yet");
    let second = rig
        .link
        .with(|probe, now| {
            // The queue is full: `closed(5)` evicts data 1, data 6 is refused, `closed(7)` evicts data 2.
            for event in [closed(5), data(6), closed(7)] {
                probe.push_event(event);
            }
            now
        })
        .unwrap();
    assert!(first <= second);
    assert_eq!(
        rig.link.losses(),
        Losses::lost(7 + 1) + Losses::evicted(2),
        "the endpoint's 7, the refused data and the two evictions as one figure"
    );
    assert_eq!(
        read_all(&rig.link),
        [(3, first), (4, first), (5, second), (7, second)]
    );
}

/// Where no event of a Session's life is waiting, one that finds the queue full evicts the oldest
/// event, so it is never refused.
#[test]
fn an_event_of_a_sessions_life_is_kept_when_the_queue_holds_only_such_events() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    rig.link
        .with(|probe, _| {
            for port in 1..=EVENTS as u16 + 1 {
                probe.push_event(closed(port));
            }
        })
        .unwrap();
    let ports: Vec<u16> = read_all(&rig.link)
        .into_iter()
        .map(|(port, _)| port)
        .collect();
    assert_eq!(ports, [2, 3, 4, 5]);
    assert_eq!(rig.link.losses(), Losses::evicted(1));
}

/// The times of the arrivals never go backwards, whether the thread or a call took the events.
#[test]
fn the_times_of_the_arrivals_never_go_backwards() {
    let mut ringing = Probe::new();
    ringing.rings = true;
    let rig = Rig::new(ringing, A_MINUTE);
    let mut times = Vec::new();
    for round in 0..8 {
        let due = rig.link.now() + Duration::from_millis(1);
        rig.link
            .with(|probe, now| {
                probe.push_event(data(round));
                probe.due = Some(due.max(now));
            })
            .unwrap();
        // Take what the thread's timer raised, or the call's own event, in between.
        until(|| {
            let read = read_all(&rig.link);
            let taken = !read.is_empty();
            times.extend(read.into_iter().map(|(_, at)| at));
            taken
        });
    }
    assert!(times.len() >= 8);
    assert!(times.windows(2).all(|pair| pair[0] <= pair[1]), "{times:?}");
}

/// `next_event` answers at once: a link with nothing queued yields `None` and does not wait.
#[test]
fn next_event_does_not_wait_for_an_event() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    assert!(rig.link.next_event().is_none());
    rig.link.with(|probe, _| probe.raise(1)).unwrap();
    assert!(rig.link.next_event().is_some());
    assert!(
        rig.link.next_event().is_none(),
        "a taken event is not read again"
    );
}

/// A zero-length UDP packet from another port reaches the endpoint; the link's own wake-up, which
/// a deadline set through `with` sends, does not.
#[test]
fn a_zero_length_udp_packet_from_another_port_reaches_the_endpoint_but_the_wakes_do_not() {
    let mut echo = Probe::new();
    echo.echoes = true;
    let rig = Rig::new(echo, LONGEST_WAIT);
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

/// An event an endpoint raises when its deadline passes, with no UDP packet, reaches `next_event`.
#[test]
fn a_deadline_that_passes_raises_its_event() {
    let mut alarm = Probe::new();
    alarm.rings = true;
    let rig = Rig::new(alarm, LONGEST_WAIT);
    rig.link
        .with(|probe, now| probe.due = Some(now + Duration::from_millis(30)))
        .unwrap();
    assert_eq!(rig.wait_for(session_reset_peer), RING.parse().unwrap());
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

/// The hook is called after a UDP packet arrives, and the event it announces is there to read.
/// Spec: the hook's call is what an application waits on instead of polling.
#[test]
fn notify_fires_after_a_udp_packet_arrives_and_the_event_is_queued() {
    let mut echo = Probe::new();
    echo.echoes = true;
    let rig = Rig::new(echo, A_MINUTE);
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other.send_to(b"x", rig.link.local_addr().unwrap()).unwrap();
    rig.woken();
    assert_eq!(
        rig.link
            .next_event()
            .and_then(|arrival| session_reset_peer(&arrival.event)),
        Some(other.local_addr().unwrap()),
        "the event is queued before the hook is called"
    );
}

/// The hook is called when a timer falls due, with no UDP packet, and the event is there to read.
#[test]
fn notify_fires_when_a_timer_raises_an_event() {
    let mut alarm = Probe::new();
    alarm.rings = true;
    let rig = Rig::new(alarm, A_MINUTE);
    rig.link
        .with(|probe, now| probe.due = Some(now + Duration::from_millis(10)))
        .unwrap();
    rig.woken();
    assert_eq!(
        rig.link
            .next_event()
            .and_then(|arrival| session_reset_peer(&arrival.event)),
        Some(RING.parse().unwrap())
    );
}

/// The hook runs on the link's own thread, which has its name, and not on the caller's.
#[test]
fn notify_runs_on_the_link_thread_which_is_named() {
    let mut echo = Probe::new();
    echo.echoes = true;
    let rig = Rig::new(echo, A_MINUTE);
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other.send_to(b"x", rig.link.local_addr().unwrap()).unwrap();
    rig.woken();
    assert_eq!(
        rig.threads.lock().unwrap().first(),
        Some(&Some("tutti-network-midi-udp".to_owned()))
    );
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
    assert_eq!(
        Arc::strong_count(&rig.link.shared),
        2,
        "the thread holds one"
    );
    rig.link.close();
    assert!(rig.link.is_closed());
    assert_eq!(
        Arc::strong_count(&rig.link.shared),
        1,
        "the thread has ended, so it holds nothing"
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
        Figures {
            waits: Waits {
                longest: Duration::ZERO,
                shortest: Duration::ZERO,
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
    let rig = Rig::new(Probe::new(), LONGEST_WAIT);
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
        Figures {
            waits: Waits {
                longest: LONGEST_WAIT,
                shortest: SHORTEST_WAIT,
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
    let rig = Rig::new(Probe::new(), LONGEST_WAIT);
    assert!(rig.link.error().is_none());
}

/// A closed link takes no UDP packet from a peer it has no Session with, and takes those of the
/// peer it has one with: the thread keeps running to hear the Bye Reply, and `close` returns only
/// once the endpoint holds no Session.
#[test]
fn a_closed_link_hears_only_the_peer_it_has_a_session_with() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let stranger = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut endpoint = Probe::new();
    endpoint.echoes = true;
    endpoint.session = Some(peer.local_addr().unwrap());
    let rig = Rig::new(endpoint, LONGEST_WAIT);
    let to = rig.link.local_addr().unwrap();
    std::thread::scope(|scope| {
        // `close` waits for the Session to end, so it runs beside the test.
        let closer = scope.spawn(|| rig.link.close());
        until(|| rig.link.is_closed());
        // The stranger's UDP packet is sent first, and loopback keeps the order: were it fed to
        // the endpoint, its event would come first.
        stranger.send_to(b"x", to).unwrap();
        peer.send_to(b"x", to).unwrap();
        assert_eq!(rig.wait_for(session_reset_peer), peer.local_addr().unwrap());
        assert!(!closer.is_finished(), "a Session is still held");
        // `with` refuses a closed link, so the test reaches the endpoint under the lock itself.
        rig.link.shared.lock().endpoint.session = None;
        closer.join().unwrap();
    });
    assert_eq!(Arc::strong_count(&rig.link.shared), 1);
}

/// `send_at` of a time already past sends at the thread's next turn: the UDP packet the endpoint
/// queues for it arrives, and nothing is left pending.
#[test]
fn send_at_a_time_already_past_sends_now() {
    let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
    receiver.set_read_timeout(Some(HANG_GUARD)).unwrap();
    let mut endpoint = Probe::new();
    endpoint.to = receiver.local_addr().unwrap();
    let rig = Rig::new(endpoint, A_MINUTE);
    let note = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    rig.link
        .hold(tutti_ump::Instant::from_micros(0), None, &[note])
        .unwrap();
    let mut buffer = [0; 16];
    let len = receiver.recv(&mut buffer).expect("the packet is sent");
    assert_eq!(len, 4);
    assert_eq!(rig.link.scheduled(), 0);
    let sent = rig.link.with(|probe, _| probe.sent.clone()).unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].2, [note]);
}

/// A `send_at` set while the thread waits a minute for a UDP packet wakes it: the packets go out
/// at their time and not at the end of the minute.
#[test]
fn send_at_a_near_time_wakes_a_thread_in_a_long_wait() {
    let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
    receiver.set_read_timeout(Some(HANG_GUARD)).unwrap();
    let mut endpoint = Probe::new();
    endpoint.to = receiver.local_addr().unwrap();
    endpoint.echoes = true;
    let rig = Rig::new(endpoint, A_MINUTE);
    // The echo of a first UDP packet is seen before `send_at`, so the thread is back in its read.
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other.send_to(b"x", rig.link.local_addr().unwrap()).unwrap();
    rig.wait_for(session_reset_peer);
    let note = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    rig.link
        .hold(rig.link.now() + Duration::from_millis(20), None, &[note])
        .unwrap();
    let mut buffer = [0; 16];
    receiver.recv(&mut buffer).expect("the packet is sent");
    assert_eq!(rig.link.scheduled(), 0);
}

/// `send_at` past what the link may hold is refused by name, with every packet of the call
/// returned and none scheduled.
#[test]
fn send_at_past_the_bound_is_refused_and_returns_the_packets() {
    let link = super::unrun();
    let note = |n: u32| Ump::masked([0x4090_0000 | (n << 8), 0x8000_0000, 0, 0]);
    let later = link.now() + Duration::from_secs(3600);
    let fits: Vec<Ump> = (0..u32::try_from(SCHEDULED).unwrap()).map(note).collect();
    link.hold(later, None, &fits).unwrap();
    assert_eq!(link.scheduled(), SCHEDULED);
    let refused = link.hold(later, None, &[note(100), note(101)]);
    match refused {
        Err(TrySendError::Full(returned)) => assert_eq!(returned, [note(100), note(101)]),
        other => panic!("not refused by name: {other:?}"),
    }
    assert_eq!(
        link.scheduled(),
        SCHEDULED,
        "none of the refused call is scheduled"
    );
}

/// `send_at` on a closed link is refused as `Disconnected` with every packet returned and none
/// scheduled: a closed link's thread sends nothing more.
#[test]
fn send_at_on_a_closed_link_is_disconnected_and_returns_the_packets() {
    let link = super::unrun();
    let note = |n: u32| Ump::masked([0x4090_0000 | (n << 8), 0x8000_0000, 0, 0]);
    link.close();
    assert!(link.is_closed());
    match link.hold(link.now(), None, &[note(1), note(2)]) {
        Err(TrySendError::Disconnected(returned)) => assert_eq!(returned, [note(1), note(2)]),
        other => panic!("not refused as disconnected: {other:?}"),
    }
    assert_eq!(link.scheduled(), 0, "none of the refused call is scheduled");
}

/// UDP packets queued by calls of several threads reach the socket in the order the endpoint queued
/// them, because each call sends before it releases the link's lock. Loopback may drop a UDP packet
/// from a full receive buffer, never reorder one from a single socket, so what arrives is
/// strictly increasing.
#[test]
fn udp_packets_queued_by_concurrent_calls_are_sent_in_the_order_they_were_queued() {
    const THREADS: u32 = 4;
    const CALLS: u32 = 300;
    let receiver = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut endpoint = Probe::new();
    endpoint.to = receiver.local_addr().unwrap();
    let rig = Rig::new(endpoint, LONGEST_WAIT);
    let link = Arc::new(rig.link);
    let senders: Vec<_> = (0..THREADS)
        .map(|thread| {
            let link = link.clone();
            std::thread::spawn(move || {
                for call in 0..CALLS {
                    // One to three UDP packets a call, so calls differ in size.
                    link.with(|e, _| e.queue(1 + (call + thread) % 3)).unwrap();
                }
            })
        })
        .collect();
    for sender in senders {
        sender.join().unwrap();
    }
    // Every call has returned, so every UDP packet it sent is already in the receive buffer.
    receiver.set_nonblocking(true).unwrap();
    let mut previous = None;
    let mut received = 0;
    let mut buffer = [0; 16];
    while let Ok(len) = receiver.recv(&mut buffer) {
        let number = u32::from_be_bytes(buffer[..len].try_into().unwrap());
        assert!(previous < Some(number), "{number} after {previous:?}");
        previous = Some(number);
        received += 1;
    }
    assert!(received > 0);
    assert_eq!(link.refused_sends(), Losses::ZERO);
}
