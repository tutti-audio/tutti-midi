//! The link over endpoints that misbehave on purpose: a flood of events, a clock that fires,
//! UDP packets numbered under the lock. `Role` is sealed, so only the crate's own tests implement
//! it.

use std::sync::Arc;
use std::time::Duration;

use tutti_network_midi::Event;
use tutti_units::Losses;
use web_time::Instant as OsInstant;

use super::{Probe, RING};
use crate::NetworkLink;
use crate::udp::{Clock, Waits};

/// The longest the test loops block in one read.
const LONGEST_WAIT: Duration = Duration::from_millis(100);

/// The shortest the test loops block in one read.
const SHORTEST_WAIT: Duration = Duration::from_millis(1);

/// A hang guard: a wait that ends in time never reaches it.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// A wait so long that a loop still in it after the guard of a test was never woken.
const A_MINUTE: Duration = Duration::from_secs(60);

/// The next event of `link` that `want` takes, skipping the others.
fn wait_for<T>(link: &NetworkLink<Probe>, mut want: impl FnMut(&Event) -> Option<T>) -> T {
    let end = OsInstant::now() + HANG_GUARD;
    loop {
        assert!(OsInstant::now() < end, "no event within the hang guard");
        match link.next_event() {
            Some(event) => {
                if let Some(found) = want(&event) {
                    return found;
                }
            }
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

/// Binds a link over `endpoint` on loopback and runs its loop on a thread.
fn linked(
    endpoint: Probe,
    longest_wait: Duration,
) -> (
    NetworkLink<Probe>,
    std::thread::JoinHandle<std::io::Result<()>>,
) {
    let (link, link_loop) = NetworkLink::over(
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
        Clock::new(),
        endpoint,
        Waits {
            longest: longest_wait,
            shortest: SHORTEST_WAIT,
        },
    );
    let runner = std::thread::spawn(move || link_loop.run());
    (link, runner)
}

/// Joins `runner` within the hang guard.
fn joined<T: Send + 'static>(runner: std::thread::JoinHandle<T>) -> T {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(runner.join()).unwrap());
    finished
        .recv_timeout(HANG_GUARD)
        .expect("the loop returns within the hang guard")
        .expect("the loop does not panic")
}

/// The link keeps no queue of its own: every event the endpoint yields is read, however many,
/// and the losses are the endpoint's alone (the cap that drops an event is the endpoint's,
/// given at its construction); 8192 is more than any cap a test endpoint is given.
#[test]
fn the_link_adds_no_cap_and_no_losses_to_the_endpoints() {
    let (link, _runner) = linked(Probe::new(), LONGEST_WAIT);
    let events = 8192;
    link.with(|probe, _| {
        probe.raise(events);
        probe.lost = 7;
    })
    .unwrap();
    assert_eq!(std::iter::from_fn(|| link.next_event()).count(), events);
    assert_eq!(link.losses(), Losses::lost(7));
}

/// `next_event` answers at once: a link with nothing queued yields `None` and does not wait.
#[test]
fn next_event_does_not_wait_for_an_event() {
    let (link, _runner) = linked(Probe::new(), A_MINUTE);
    assert!(link.next_event().is_none());
    link.with(|probe, _| probe.raise(1)).unwrap();
    assert!(link.next_event().is_some());
    assert!(
        link.next_event().is_none(),
        "a taken event is not read again"
    );
}

/// A zero-length UDP packet from another port reaches the endpoint; the link's own wake-up, which
/// a deadline set through `with` sends, does not.
#[test]
fn a_zero_length_udp_packet_from_another_port_reaches_the_endpoint_but_the_wakes_do_not() {
    let mut echo = Probe::new();
    echo.echoes = true;
    let (link, _runner) = linked(echo, LONGEST_WAIT);
    let to = link.local_addr().unwrap();
    let other = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let other_addr = other.local_addr().unwrap();
    let from_other = |event: &Event| match event {
        Event::SessionReset { peer } => Some(*peer),
        _ => None,
    };

    other.send_to(&[], to).unwrap();
    assert_eq!(wait_for(&link, from_other), other_addr);

    // The wake goes out inside `with`, before the next UDP packet is sent, and loopback keeps their
    // order: were the wake fed to the endpoint, its event would come first.
    link.with(|probe, now| probe.due = Some(now)).unwrap();
    other.send_to(b"x", to).unwrap();
    assert_eq!(wait_for(&link, from_other), other_addr);
}

/// An event an endpoint raises when its deadline passes, with no UDP packet, reaches `next_event`.
#[test]
fn a_deadline_that_passes_raises_its_event() {
    let mut alarm = Probe::new();
    alarm.rings = true;
    let (link, _runner) = linked(alarm, LONGEST_WAIT);
    link.with(|probe, now| probe.due = Some(now + Duration::from_millis(30)))
        .unwrap();
    let peer = wait_for(&link, |e| match e {
        Event::SessionReset { peer } => Some(*peer),
        _ => None,
    });
    assert_eq!(peer, RING.parse().unwrap());
}

/// A deadline set while the loop waits a minute for a UDP packet wakes it: the loop turns at the
/// deadline, not at the end of the minute, so the event arrives within the hang guard.
#[test]
fn a_deadline_set_while_the_loop_waits_a_minute_wakes_it() {
    let mut alarm = Probe::new();
    alarm.rings = true;
    let (link, _runner) = linked(alarm, A_MINUTE);
    // The loop is in its first read, which lasts the longest wait.
    std::thread::sleep(Duration::from_millis(50));
    link.with(|probe, now| probe.due = Some(now + Duration::from_millis(30)))
        .unwrap();
    wait_for(&link, |e| {
        matches!(e, Event::SessionReset { .. }).then_some(())
    });
}

/// Closing makes `run` return `Ok`, though the loop was in a read that lasts a minute: the close
/// wakes it.
#[test]
fn run_returns_ok_after_close() {
    let (link, runner) = linked(Probe::new(), A_MINUTE);
    std::thread::sleep(Duration::from_millis(50));
    link.close();
    assert!(joined(runner).is_ok());
}

/// `run` returns the socket's error: a zero read timeout is one the socket refuses.
#[test]
fn run_returns_the_error_of_its_socket() {
    let (_link, link_loop) = NetworkLink::over(
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
        Clock::new(),
        Probe::new(),
        Waits {
            longest: Duration::ZERO,
            shortest: Duration::ZERO,
        },
    );
    let error = link_loop.run().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
}

/// A closed link takes no UDP packet from a peer it has no Session with, and takes those of the
/// peer it has one with: the loop keeps running to hear the Bye Reply.
#[test]
fn a_closed_link_hears_only_the_peer_it_has_a_session_with() {
    let peer = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let stranger = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut endpoint = Probe::new();
    endpoint.echoes = true;
    endpoint.session = Some(peer.local_addr().unwrap());
    let (link, runner) = linked(endpoint, LONGEST_WAIT);
    link.close();
    let to = link.local_addr().unwrap();
    // The stranger's UDP packet is sent first, and loopback keeps the order: were it fed to the
    // endpoint, its event would come first.
    stranger.send_to(b"x", to).unwrap();
    peer.send_to(b"x", to).unwrap();
    let heard = wait_for(&link, |e| match e {
        Event::SessionReset { peer } => Some(*peer),
        _ => None,
    });
    assert_eq!(heard, peer.local_addr().unwrap());
    link.with(|probe, _| probe.session = None).unwrap();
    assert!(joined(runner).is_ok());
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
    let link = Arc::new(linked(endpoint, LONGEST_WAIT).0);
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
