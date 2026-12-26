use super::super::state::is_per_destination;
use super::rig::*;
use super::*;

/// A link with no thread whose endpoint has `count` UDP packets queued.
fn queued(count: u32) -> NetworkLink<Probe> {
    let link = unstarted_link();
    link.shared.lock().endpoint.queue(count);
    link
}

/// Sends what the link's endpoint has queued, through `send`.
fn send_queued(
    link: &NetworkLink<Probe>,
    send: impl FnMut(&Transmit) -> io::Result<()>,
) -> io::Result<()> {
    link.shared.exchange(|_| (), send).1
}

#[test]
fn the_udp_packets_are_sent_in_the_order_the_endpoint_queued_them() {
    let link = queued(4);
    let mut sent = Vec::new();
    send_queued(&link, |t| {
        sent.push(t.udp_packet[3]);
        Ok(())
    })
    .unwrap();
    assert_eq!(sent, [0, 1, 2, 3]);
    assert_eq!(link.refused_sends(), Losses::ZERO);
}

#[test]
fn a_udp_packet_refused_for_its_destination_is_counted_and_the_rest_still_go() {
    let link = queued(5);
    let mut sent = Vec::new();
    send_queued(&link, |t| match t.udp_packet[3] {
        1 => Err(io::ErrorKind::HostUnreachable.into()),
        3 => Err(io::ErrorKind::ConnectionRefused.into()),
        tag => {
            sent.push(tag);
            Ok(())
        }
    })
    .unwrap();
    assert_eq!(sent, [0, 2, 4]);
    assert_eq!(link.refused_sends(), Losses::lost(2));
}

#[test]
fn the_count_of_refused_sends_accumulates_across_calls() {
    let link = queued(0);
    for _ in 0..3 {
        link.shared.lock().endpoint.queue(1);
        send_queued(&link, |_| Err(io::ErrorKind::NetworkUnreachable.into())).unwrap();
    }
    assert_eq!(link.refused_sends(), Losses::lost(3));
}

#[test]
fn a_socket_error_is_returned_and_ends_the_sending_of_the_rest() {
    let link = queued(3);
    let mut tried = Vec::new();
    let error = send_queued(&link, |t| {
        tried.push(t.udp_packet[3]);
        if t.udp_packet[3] == 1 {
            Err(io::ErrorKind::PermissionDenied.into())
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(tried, [0, 1]);
    // The packet after the socket's error was discarded and is counted.
    assert_eq!(link.refused_sends(), Losses::lost(1));
    // Nothing is left to send again.
    send_queued(&link, |_| panic!("nothing is queued")).unwrap();
}

#[test]
fn a_deadline_is_earlier_than_none_and_than_a_later_one_but_not_than_an_equal_or_earlier_one() {
    let due_at = |micros| Some(Instant::from_micros(micros));
    assert!(has_moved_earlier(None, due_at(5)), "none to some");
    assert!(has_moved_earlier(due_at(5), due_at(4)));
    assert!(!has_moved_earlier(due_at(5), due_at(5)));
    assert!(!has_moved_earlier(due_at(5), due_at(6)));
    assert!(
        !has_moved_earlier(due_at(5), None),
        "a deadline that went away"
    );
    assert!(!has_moved_earlier(None, None));
}

/// A call wakes the thread when it sets a deadline earlier than the one it waits for, a
/// deadline where there was none included, and in no other case.
#[test]
fn a_call_wakes_the_thread_only_when_the_deadline_moves_earlier() {
    let link = unstarted_link();
    let set = |after: Option<Duration>| {
        link.with_endpoint(|probe, now| probe.due = after.map(|after| now + after))
            .unwrap();
        wakes(&link)
    };
    let second = Duration::from_secs(1);
    assert_eq!(set(Some(2 * second)), 1, "none to some");
    assert_eq!(set(Some(3 * second)), 0, "later");
    assert_eq!(set(Some(second)), 1, "earlier");
    assert_eq!(set(None), 0, "the deadline went away");
    link.with_endpoint(|probe, _| probe.queue(1)).unwrap();
    assert_eq!(wakes(&link), 0, "no deadline moved");
}

/// Closing wakes the thread once, and a second close is no second wake.
#[test]
fn close_wakes_the_thread_once() {
    let link = unstarted_link();
    link.close();
    assert_eq!(wakes(&link), 1);
    link.close();
    assert_eq!(wakes(&link), 0);
}

/// `send` of a Client that was established reports the socket's own error, not the endpoint's
/// refusal: here the Host's address is IPv6 and the socket IPv4, so the socket cannot send to it.
#[test]
fn a_send_the_socket_cannot_make_is_a_socket_error() {
    use std::num::{NonZeroU8, NonZeroUsize};
    use tutti_network_midi::authentication::{Admission, Credentials};
    use tutti_network_midi::config::{AuthFailureDelay, AuthThrottle, EventCapacity};
    use tutti_network_midi::{EndpointIdentity, Host, HostConfig};

    let identity = EndpointIdentity::new("Laptop", "CLIENT-1").unwrap();
    let host_addr: SocketAddr = "[::1]:9".parse().unwrap();
    let events = EventCapacity::new(16).unwrap();
    let new_client = |now| {
        Client::new(
            identity,
            Credentials::default(),
            Builder::new().session().unwrap(),
            host_addr,
            events,
            now,
        )
    };
    let clock = Clock::new();
    let link = NetworkLink::with_socket(
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        clock,
        new_client(clock.now()),
        settings(None),
    );
    // The Invitation cannot be sent either; the endpoint has still invited.
    assert!(
        link.with_endpoint(|client, now| client.connect(now))
            .is_err()
    );

    // A Host answers an Invitation made by a twin Client, and the link's Client hears the answer.
    let mut host = Host::new(
        HostConfig::new(
            identity,
            Admission::Open,
            NonZeroUsize::new(1).unwrap(),
            events,
            Builder::new().session().unwrap(),
            AuthThrottle::new(
                NonZeroU8::new(1).unwrap(),
                AuthFailureDelay::new(Duration::from_millis(100)).unwrap(),
            ),
        ),
        crate::OsNonceSource,
    );
    let mut twin = new_client(Instant::from_micros(0));
    twin.connect(Instant::from_micros(0));
    let invitation = twin.next_transmit().unwrap();
    let client_addr: SocketAddr = "[::1]:10".parse().unwrap();
    host.on_udp_packet(client_addr, &invitation.udp_packet, Instant::from_micros(1));
    let reply = host.next_transmit().unwrap();
    // The link's Client sends nothing in answer; the reply establishes its Session.
    link.with_endpoint(|client, now| client.on_udp_packet(host_addr, &reply.udp_packet, now))
        .unwrap();
    assert_eq!(
        link.with_endpoint(|client, _| client.state()).unwrap(),
        tutti_network_midi::session::State::EstablishedSession
    );

    let note = note_on(60);
    assert!(matches!(link.send(&[note]), Err(Error::Socket(_))));
}

/// A send before any Session is open is the endpoint's refusal, whichever role sends.
#[test]
fn a_send_with_no_session_is_an_endpoint_error() {
    let identity = tutti_network_midi::EndpointIdentity::new("Studio", "HOST-1").unwrap();
    let note = note_on(60);
    let host = NetworkLink::host("127.0.0.1:0", identity).unwrap();
    let peer = "127.0.0.1:9".parse().unwrap();
    assert!(matches!(
        host.send(peer, &[note]),
        Err(Error::Endpoint(
            tutti_network_midi::session::SendError::SessionNotEstablished {
                state: tutti_network_midi::session::State::Idle
            }
        ))
    ));
    let client = NetworkLink::connect("127.0.0.1:9", identity).unwrap();
    assert!(matches!(
        client.send(&[note]),
        Err(Error::Endpoint(
            tutti_network_midi::session::SendError::SessionNotEstablished {
                state: tutti_network_midi::session::State::PendingInvitation
            }
        ))
    ));
}

/// A `send_at` that sets the earliest time wakes the thread, and a later one does not.
#[test]
fn send_at_wakes_the_thread_only_when_it_is_the_earliest_time() {
    let link = unstarted_link();
    let hour = Duration::from_secs(3600);
    let now = link.now();
    link.schedule_send(now + 2 * hour, None, &[note(1)])
        .unwrap();
    assert_eq!(wakes(&link), 1, "none to some");
    link.schedule_send(now + 3 * hour, None, &[note(2)])
        .unwrap();
    assert_eq!(wakes(&link), 0, "later");
    link.schedule_send(now + hour, None, &[note(3)]).unwrap();
    assert_eq!(wakes(&link), 1, "earlier");
    assert_eq!(link.scheduled(), 3);
}

/// Send errors that are a destination's, not the socket's.
#[test]
fn an_error_is_a_destinations_when_the_peer_cannot_be_reached_and_the_socket_s_otherwise() {
    for kind in [
        io::ErrorKind::HostUnreachable,
        io::ErrorKind::NetworkUnreachable,
        io::ErrorKind::NetworkDown,
        io::ErrorKind::ConnectionRefused,
        io::ErrorKind::ConnectionReset,
        io::ErrorKind::AddrNotAvailable,
    ] {
        assert!(is_per_destination(kind), "{kind:?}");
    }
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::BrokenPipe,
        io::ErrorKind::OutOfMemory,
        io::ErrorKind::Interrupted,
    ] {
        assert!(!is_per_destination(kind), "{kind:?}");
    }
}

/// A send that is blocked keeps no reader waiting: the lock the reads take is free while the socket
/// is written to, and what was queued is read.
#[test]
fn a_read_does_not_wait_for_a_send_that_is_blocked() {
    let link = Arc::new(queued(1));
    link.shared.lock().endpoint.raise(1, instant(1));
    let (entered, sending) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let sender = std::thread::spawn({
        let link = Arc::clone(&link);
        move || {
            send_queued(&link, |_| {
                entered.send(()).unwrap();
                released.recv_timeout(HANG_GUARD).expect("released");
                Ok(())
            })
        }
    });
    sending.recv_timeout(HANG_GUARD).expect("the send starts");
    assert!(
        link.shared.locked.try_lock().is_some(),
        "the lock is taken across the send, so a read would wait for it"
    );
    assert!(link.next_event().is_some());
    release.send(()).unwrap();
    sender.join().unwrap().unwrap();
}

/// UDP packets queued by calls of several threads reach the socket in the order the endpoint queued
/// them, because each call sends before it gives up the link's sending lock. The calls queue fewer
/// UDP packets than the receive buffer takes, so every one arrives, and each carries the number the
/// endpoint gave it: the numbers received are 0, 1, 2 and so on without a gap or a swap.
#[test]
fn udp_packets_queued_by_concurrent_calls_are_sent_in_the_order_they_were_queued() {
    const THREADS: u32 = 4;
    const CALLS: u32 = 16;
    let receiver = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut endpoint = Probe::new();
    endpoint.destination = receiver.local_addr().unwrap();
    let rig = Rig::new(endpoint, MAX_WAIT);
    let link = Arc::new(rig.link);
    let senders: Vec<_> = (0..THREADS)
        .map(|thread| {
            let link = link.clone();
            std::thread::spawn(move || {
                for call in 0..CALLS {
                    // One to three UDP packets a call, so calls differ in size.
                    link.with_endpoint(|e, _| e.queue(1 + (call + thread) % 3))
                        .unwrap();
                }
            })
        })
        .collect();
    for sender in senders {
        sender.join().unwrap();
    }
    // Every call has returned, so every UDP packet it sent is already in the receive buffer.
    receiver.set_nonblocking(true).unwrap();
    let queued: u32 = (0..THREADS)
        .flat_map(|thread| (0..CALLS).map(move |call| 1 + (call + thread) % 3))
        .sum();
    let mut received = 0;
    let mut buffer = [0; 16];
    while let Ok(len) = receiver.recv(&mut buffer) {
        let number = u32::from_be_bytes(buffer[..len].try_into().unwrap());
        assert_eq!(number, received, "out of order or missing");
        received += 1;
    }
    assert_eq!(received, queued);
    assert_eq!(link.refused_sends(), Losses::ZERO);
}
