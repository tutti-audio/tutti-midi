use super::*;
use std::collections::VecDeque;
use std::net::SocketAddr;
use tutti_network_midi::Event;
use tutti_network_midi::session::SendError;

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
    /// The peer it holds a Session with, which keeps a closed link's thread running.
    pub(super) session: Option<SocketAddr>,
    /// What `send_packets` was given, in order.
    pub(super) sent: Vec<(Instant, Option<SocketAddr>, Vec<Ump>)>,
    /// Whether `send_packets` refuses, as an endpoint with no Session does.
    pub(super) refuses: bool,
    /// Whether `on_timeout` panics once `due` has passed.
    pub(super) panics: bool,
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
            sent: Vec::new(),
            refuses: false,
            panics: false,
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

    /// Holds `event` for `next_event`.
    pub(super) fn push_event(&mut self, event: Event) {
        self.events.push_back(event);
    }

    /// Holds `count` events for `next_event`.
    pub(super) fn raise(&mut self, count: usize) {
        self.events.extend((0..count).map(|_| Event::SessionReset {
            peer: RING.parse().unwrap(),
        }));
    }
}

impl Role for Probe {}

impl crate::role::Sealed for Probe {
    fn on_udp_packet(&mut self, from: SocketAddr, _: &[u8], _: Instant) {
        if self.echoes {
            self.events.push_back(Event::SessionReset { peer: from });
        }
    }
    fn on_timeout(&mut self, now: Instant) {
        if self.due.is_some_and(|due| due <= now) {
            assert!(!self.panics, "the probe panics when it is due");
            self.due = None;
            if self.rings {
                self.raise(1);
            }
        }
    }
    fn send_packets(
        &mut self,
        now: Instant,
        peer: Option<SocketAddr>,
        packets: &[Ump],
    ) -> Result<(), SendError> {
        if self.refuses {
            return Err(SendError::SessionNotEstablished {
                state: tutti_network_midi::session::State::Idle,
            });
        }
        self.sent.push((now, peer, packets.to_vec()));
        // One UDP packet goes out for the call, as the endpoint's would.
        self.queue(1);
        Ok(())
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
    Locked::new(endpoint, SCHEDULED, EVENTS)
}

/// The most UMP packets the links of the tests hold for `send_at`.
pub(super) const SCHEDULED: usize = 8;

/// The most events the links of the tests queue for `next_event`.
pub(super) const EVENTS: usize = 4;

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

/// A link over a loopback socket with no thread, so what `wake_thread` sends stays in the
/// socket's queue for the test to count.
fn unrun() -> NetworkLink<Probe> {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    NetworkLink::over(socket, Clock::new(), Probe::new(), figures(None))
}

/// The waits of the links the tests make.
pub(super) const WAITS: Waits = Waits {
    longest: Duration::from_millis(100),
    shortest: Duration::from_millis(1),
};

/// The figures of the links the tests make, with `notify` as their hook.
pub(super) fn figures(notify: Option<Notify>) -> Figures {
    Figures {
        event_capacity: EVENTS,
        waits: WAITS,
        scheduled_capacity: SCHEDULED,
        notify,
    }
}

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

/// A call wakes the thread when it sets a deadline earlier than the one it waits for, a
/// deadline where there was none included, and in no other case.
#[test]
fn a_call_wakes_the_thread_only_when_the_deadline_moves_earlier() {
    let link = unrun();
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

/// Closing wakes the thread once, and a second close is no second wake.
#[test]
fn close_wakes_the_thread_once() {
    let link = unrun();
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
    let link = NetworkLink::over(
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        clock,
        new_client(clock.now()),
        figures(None),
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
    let identity = tutti_network_midi::EndpointIdentity::new("Studio", "HOST-1").unwrap();
    let note = tutti_ump::Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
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

fn note(n: u32) -> Ump {
    Ump::masked([0x4090_0000 | (n << 8), 0x8000_0000, 0, 0])
}

fn at(micros: u64) -> Instant {
    Instant::from_micros(micros)
}

/// Scheduled packets reach the endpoint at their time and not before, in the order of their times.
/// The test passes constructed instants: no clock is read.
#[test]
fn scheduled_packets_reach_the_endpoint_at_their_time_and_not_before() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED, EVENTS);
    let peer = Some("127.0.0.1:9".parse().unwrap());
    locked.scheduled.push(at(300), peer, &[note(3)]).unwrap();
    locked
        .scheduled
        .push(at(100), None, &[note(1), note(2)])
        .unwrap();
    assert_eq!(locked.due(), Some(at(100)));

    locked.turn(at(99));
    assert!(locked.endpoint.sent.is_empty(), "before the first time");
    assert_eq!(locked.scheduled.len(), 3);

    locked.turn(at(100));
    assert_eq!(
        locked.endpoint.sent,
        [(at(100), None, vec![note(1), note(2)])]
    );
    assert_eq!(locked.due(), Some(at(300)));

    locked.turn(at(299));
    assert_eq!(locked.endpoint.sent.len(), 1, "before the second time");

    // A turn that comes late sends what fell due, the endpoint told the turn's time.
    locked.turn(at(1_000));
    assert_eq!(locked.endpoint.sent[1], (at(1_000), peer, vec![note(3)]));
    assert_eq!(locked.scheduled.len(), 0);
    assert_eq!(locked.due(), None);
    assert_eq!(locked.unsent, Losses::ZERO);
}

/// A time already past is sent at the next turn.
#[test]
fn scheduled_packets_of_a_past_time_are_sent_at_the_next_turn() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED, EVENTS);
    locked.scheduled.push(at(5), None, &[note(1)]).unwrap();
    locked.turn(at(1_000_000));
    assert_eq!(locked.endpoint.sent.len(), 1);
}

/// The next turn is due at the earlier of the endpoint's deadline and the scheduled packets' time.
#[test]
fn the_thread_is_due_at_the_earlier_of_the_deadline_and_the_held_time() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED, EVENTS);
    assert_eq!(locked.due(), None);
    locked.endpoint.due = Some(at(50));
    assert_eq!(locked.due(), Some(at(50)));
    locked.scheduled.push(at(70), None, &[note(1)]).unwrap();
    assert_eq!(locked.due(), Some(at(50)));
    locked.scheduled.push(at(20), None, &[note(2)]).unwrap();
    assert_eq!(locked.due(), Some(at(20)));
}

/// Scheduled packets the endpoint refuses when their time comes are dropped and counted as unsent.
#[test]
fn scheduled_packets_the_endpoint_refuses_are_counted_unsent() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED, EVENTS);
    locked.endpoint.refuses = true;
    locked
        .scheduled
        .push(at(1), None, &[note(1), note(2)])
        .unwrap();
    locked.scheduled.push(at(2), None, &[note(3)]).unwrap();
    locked.turn(at(10));
    assert_eq!(locked.unsent, Losses::lost(3));
    assert!(locked.endpoint.sent.is_empty());
    assert_eq!(
        locked.scheduled.len(),
        0,
        "a refused send is not scheduled again"
    );
}

/// `turn` reports a timer that was due, and only that.
#[test]
fn a_turn_reports_whether_a_timer_fell_due() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED, EVENTS);
    assert!(!locked.turn(at(10)), "no timer");
    locked.endpoint.due = Some(at(50));
    assert!(!locked.turn(at(49)));
    assert!(locked.turn(at(50)));
}

/// A `send_at` that sets the earliest time wakes the thread, and a later one does not.
#[test]
fn send_at_wakes_the_thread_only_when_it_is_the_earliest_time() {
    let link = unrun();
    let hour = Duration::from_secs(3600);
    let now = link.now();
    link.hold(now + 2 * hour, None, &[note(1)]).unwrap();
    assert_eq!(wakes(&link), 1, "none to some");
    link.hold(now + 3 * hour, None, &[note(2)]).unwrap();
    assert_eq!(wakes(&link), 0, "later");
    link.hold(now + hour, None, &[note(3)]).unwrap();
    assert_eq!(wakes(&link), 1, "earlier");
    assert_eq!(link.scheduled(), 3);
}

/// The events of a Session's life are the ones the endpoint's own queue keeps first; `is_lifecycle`
/// matches every `Event` variant without a wildcard, so a variant the spec crate adds fails to
/// compile until it is classed.
#[test]
fn the_events_of_a_sessions_life_are_classed_apart_from_data() {
    let peer: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let remote = tutti_network_midi::EndpointIdentity::new("Keys", "DEV-1").unwrap();
    let reason =
        tutti_ump::reserved::MaybeReserved::from(tutti_network_midi::bye::Reason::PowerDown);
    assert!(is_lifecycle(&Event::Established { peer, remote }));
    assert!(is_lifecycle(&Event::Invitation { peer, remote }));
    assert!(is_lifecycle(&Event::Closed {
        peer,
        ended_by: tutti_network_midi::session::EndedBy::Local,
        reason,
    }));
    assert!(!is_lifecycle(&Event::SessionReset { peer }));
    assert!(!is_lifecycle(&Event::Ump {
        peer,
        packet: Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]),
    }));
}
