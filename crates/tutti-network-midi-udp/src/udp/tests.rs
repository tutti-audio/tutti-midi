use super::*;
use std::collections::VecDeque;
use std::net::SocketAddr;
use tutti_network_midi::Event;

mod roles;

/// A [`Role`] that stands in for an endpoint: it queues what a test tells it to, reports a
/// deadline a test sets, and raises events the way a test configures.
#[derive(Debug)]
pub(super) struct Probe {
    /// Where the UDP packets it queues go.
    pub(super) to: SocketAddr,
    /// The number the next queued UDP packet carries, big endian.
    next: u32,
    queued: VecDeque<Transmit>,
    events: VecDeque<Event>,
    /// What `losses` reports.
    pub(super) lost: u64,
    /// What `deadline` reports.
    pub(super) due: Option<Instant>,
    /// Whether `on_timeout` raises a [`Event::SessionReset`] from [`RING`] once `due` has passed.
    pub(super) rings: bool,
    /// Whether `on_udp_packet` raises a [`Event::SessionReset`] from the sender.
    pub(super) echoes: bool,
    /// The peer it holds a Session with, which keeps a closed link's loop running.
    pub(super) session: Option<SocketAddr>,
}

/// The peer of the event a ringing [`Probe`] raises.
pub(super) const RING: &str = "127.0.0.1:9";

impl Probe {
    pub(super) fn new() -> Self {
        Self {
            to: SocketAddr::from(([127, 0, 0, 1], 9)),
            next: 0,
            queued: VecDeque::new(),
            events: VecDeque::new(),
            lost: 0,
            due: None,
            rings: false,
            echoes: false,
            session: None,
        }
    }

    /// Queues `count` numbered UDP packets for [`to`](Self::to).
    pub(super) fn queue(&mut self, count: u32) {
        for _ in 0..count {
            self.queued.push_back(Transmit {
                to: self.to,
                udp_packet: self.next.to_be_bytes().to_vec(),
            });
            self.next += 1;
        }
    }

    /// Holds `count` events for `next_event`.
    pub(super) fn raise(&mut self, count: usize) {
        self.events.extend((0..count).map(|_| Event::SessionReset {
            peer: RING.parse().unwrap(),
        }));
    }
}

impl crate::role::sealed::Sealed for Probe {}

impl Role for Probe {
    fn on_udp_packet(&mut self, from: SocketAddr, _: &[u8], _: Instant) {
        if self.echoes {
            self.events.push_back(Event::SessionReset { peer: from });
        }
    }
    fn on_timeout(&mut self, now: Instant) {
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
            if self.rings {
                self.raise(1);
            }
        }
    }
    fn next_transmit(&mut self) -> Option<Transmit> {
        self.queued.pop_front()
    }
    fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }
    fn losses(&self) -> Losses {
        Losses::lost(self.lost)
    }
    fn deadline(&self) -> Option<Instant> {
        self.due
    }
    fn power_down(&mut self, _: Instant) {}
    fn is_idle(&self) -> bool {
        self.session.is_none()
    }
    fn has_session_with(&self, peer: SocketAddr) -> bool {
        self.session == Some(peer)
    }
}

fn queued(count: u32) -> Locked<Probe> {
    let mut endpoint = Probe::new();
    endpoint.queue(count);
    Locked {
        endpoint,
        refused: Losses::ZERO,
        closed: false,
    }
}

#[test]
fn the_udp_packets_are_sent_in_the_order_the_endpoint_queued_them() {
    let mut locked = queued(4);
    let mut sent = Vec::new();
    locked
        .send_all(|t| {
            sent.push(t.udp_packet[3]);
            Ok(())
        })
        .unwrap();
    assert_eq!(sent, [0, 1, 2, 3]);
    assert_eq!(locked.refused, Losses::ZERO);
}

#[test]
fn a_udp_packet_refused_for_its_destination_is_counted_and_the_rest_still_go() {
    let mut locked = queued(5);
    let mut sent = Vec::new();
    locked
        .send_all(|t| match t.udp_packet[3] {
            1 => Err(io::ErrorKind::HostUnreachable.into()),
            3 => Err(io::ErrorKind::ConnectionRefused.into()),
            tag => {
                sent.push(tag);
                Ok(())
            }
        })
        .unwrap();
    assert_eq!(sent, [0, 2, 4]);
    assert_eq!(locked.refused, Losses::lost(2));
}

#[test]
fn the_count_of_refused_sends_accumulates_across_calls() {
    let mut locked = queued(0);
    for _ in 0..3 {
        locked.endpoint.queue(1);
        locked
            .send_all(|_| Err(io::ErrorKind::NetworkUnreachable.into()))
            .unwrap();
    }
    assert_eq!(locked.refused, Losses::lost(3));
}

#[test]
fn a_socket_error_is_returned_and_ends_the_sending_of_the_rest() {
    let mut locked = queued(3);
    let mut tried = Vec::new();
    let error = locked
        .send_all(|t| {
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
    assert_eq!(locked.refused, Losses::ZERO);
    // Nothing is left to send again.
    locked.send_all(|_| panic!("nothing is queued")).unwrap();
}

#[test]
fn a_deadline_is_earlier_than_none_and_than_a_later_one_but_not_than_an_equal_or_earlier_one() {
    let at = |micros| Some(Instant::from_micros(micros));
    assert!(moved_earlier(None, at(5)), "none to some");
    assert!(moved_earlier(at(5), at(4)));
    assert!(!moved_earlier(at(5), at(5)));
    assert!(!moved_earlier(at(5), at(6)));
    assert!(!moved_earlier(at(5), None), "a deadline that went away");
    assert!(!moved_earlier(None, None));
}

/// A link over a loopback socket whose loop is not run, so what `wake_loop` sends stays in the
/// socket's queue for the test to count.
fn unrun() -> (NetworkLink<Probe>, LinkLoop<Probe>) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    NetworkLink::over(socket, Clock::new(), Probe::new(), WAITS)
}

/// The waits of the links the tests make.
pub(super) const WAITS: Waits = Waits {
    longest: Duration::from_millis(100),
    shortest: Duration::from_millis(1),
};

/// The zero-length UDP packets from the link's own port waiting in its socket.
fn wakes(link: &NetworkLink<Probe>) -> usize {
    let own = link.local_addr().unwrap();
    let mut wakes = 0;
    let mut buffer = [0; 16];
    while let Ok((len, from)) = link.shared.socket.recv_from(&mut buffer) {
        assert_eq!((len, from), (0, own), "only wakes are sent here");
        wakes += 1;
    }
    wakes
}

/// A call wakes the loop when it sets a deadline earlier than the one the loop waits for, a
/// deadline where there was none included, and in no other case.
#[test]
fn a_call_wakes_the_loop_only_when_the_deadline_moves_earlier() {
    let (link, _link_loop) = unrun();
    let set = |after: Option<Duration>| {
        link.with(|probe, now| probe.due = after.map(|after| now + after))
            .unwrap();
        wakes(&link)
    };
    let second = Duration::from_secs(1);
    assert_eq!(set(Some(2 * second)), 1, "none to some");
    assert_eq!(set(Some(3 * second)), 0, "later");
    assert_eq!(set(Some(second)), 1, "earlier");
    assert_eq!(set(None), 0, "the deadline went away");
    link.with(|probe, _| probe.queue(1)).unwrap();
    assert_eq!(wakes(&link), 0, "no deadline moved");
}

/// Closing wakes the loop once, and a second close is no second wake.
#[test]
fn close_wakes_the_loop_once() {
    let (link, _link_loop) = unrun();
    link.close();
    assert_eq!(wakes(&link), 1);
    link.close();
    assert_eq!(wakes(&link), 0);
}

/// A closed link that still holds a Session with its peer keeps its loop running, and the loop
/// returns once the endpoint is idle.
#[test]
fn a_closed_link_runs_its_loop_until_the_endpoint_is_idle() {
    let (link, link_loop) = unrun();
    link.with(|probe, _| probe.session = Some("127.0.0.1:9".parse().unwrap()))
        .unwrap();
    link.close();
    let runner = std::thread::spawn(move || link_loop.run());
    std::thread::sleep(Duration::from_millis(50));
    assert!(!runner.is_finished(), "a Session is still held");
    link.with(|probe, _| probe.session = None).unwrap();
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(runner.join()).unwrap());
    let returned = finished
        .recv_timeout(Duration::from_secs(30))
        .expect("the loop returns within the hang guard")
        .expect("the loop does not panic");
    assert!(returned.is_ok());
}

/// `send` of a Client that was established reports the socket's own error, not the endpoint's
/// refusal: here the Host's address is IPv6 and the socket IPv4, so the socket cannot send to it.
#[test]
fn a_send_the_socket_cannot_make_is_a_socket_error() {
    use std::num::{NonZeroU8, NonZeroUsize};
    use tutti_network_midi::authentication::{Admission, Credentials};
    use tutti_network_midi::config::{AuthFailureDelay, AuthThrottle, EventCapacity};
    use tutti_network_midi::{EndpointIdentity, Host, HostConfig};
    use tutti_ump::stream::{EndpointName, ProductInstanceId};

    let identity = EndpointIdentity::new(
        EndpointName::new("Laptop").unwrap(),
        ProductInstanceId::new("CLIENT-1").unwrap(),
    )
    .unwrap();
    let host_addr: SocketAddr = "[::1]:9".parse().unwrap();
    let events = EventCapacity::new(NonZeroUsize::new(16).unwrap());
    let new_client = |now| {
        Client::new(
            identity,
            Credentials::default(),
            builder::default_session(),
            host_addr,
            events,
            now,
        )
    };
    let clock = Clock::new();
    let (link, _loop) = NetworkLink::over(
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        clock,
        new_client(clock.now()),
        WAITS,
    );
    // The Invitation cannot be sent either; the endpoint has still invited.
    assert!(link.with(|client, now| client.connect(now)).is_err());

    // A Host answers an Invitation made by a twin Client, and the link's Client hears the answer.
    let mut host = Host::new(
        HostConfig::new(
            identity,
            Admission::Open,
            NonZeroUsize::new(1).unwrap(),
            events,
            builder::default_session(),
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
    link.with(|client, now| client.on_udp_packet(host_addr, &reply.udp_packet, now))
        .unwrap();
    assert_eq!(
        link.with(|client, _| client.state()).unwrap(),
        tutti_network_midi::session::State::EstablishedSession
    );

    let note = tutti_ump::Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    assert!(matches!(link.send(&[note]), Err(Error::Socket(_))));
}

/// A send before any Session is open is the endpoint's refusal, whichever role sends.
#[test]
fn a_send_with_no_session_is_an_endpoint_error() {
    use tutti_ump::stream::{EndpointName, ProductInstanceId};
    let identity = tutti_network_midi::EndpointIdentity::new(
        EndpointName::new("Studio").unwrap(),
        ProductInstanceId::new("HOST-1").unwrap(),
    )
    .unwrap();
    let note = tutti_ump::Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let (host, _loop) = NetworkLink::host("127.0.0.1:0".parse().unwrap(), identity).unwrap();
    let peer = "127.0.0.1:9".parse().unwrap();
    assert!(matches!(
        host.send(peer, &[note]),
        Err(Error::Endpoint(
            tutti_network_midi::session::SendError::SessionNotEstablished {
                state: tutti_network_midi::session::State::Idle
            }
        ))
    ));
    let (client, _loop) = NetworkLink::connect("127.0.0.1:9".parse().unwrap(), identity).unwrap();
    assert!(matches!(
        client.send(&[note]),
        Err(Error::Endpoint(
            tutti_network_midi::session::SendError::SessionNotEstablished {
                state: tutti_network_midi::session::State::PendingInvitation
            }
        ))
    ));
}
