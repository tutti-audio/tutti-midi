use super::*;
use std::collections::VecDeque;
use std::net::SocketAddr;
use tutti_network_midi::Event;

mod roles;

/// A [`Role`] that stands in for an endpoint: it queues what a test tells it to, reports a
/// deadline a test sets, and raises events the way a test configures.
#[derive(Debug)]
pub(super) struct Probe {
    /// Where the datagrams it queues go.
    pub(super) to: SocketAddr,
    /// The number the next queued datagram carries, big endian.
    next: u32,
    queued: VecDeque<Transmit>,
    events: VecDeque<Event>,
    /// What `dropped` reports.
    pub(super) lost: u64,
    /// What `deadline` reports.
    pub(super) due: Option<Instant>,
    /// Whether `on_timeout` raises a [`Event::Reset`] from [`RING`] once `due` has passed.
    pub(super) rings: bool,
    /// Whether `on_message` raises a [`Event::Reset`] from the sender.
    pub(super) echoes: bool,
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
        }
    }

    /// Queues `count` numbered datagrams for [`to`](Self::to).
    pub(super) fn queue(&mut self, count: u32) {
        for _ in 0..count {
            self.queued.push_back(Transmit {
                to: self.to,
                datagram: self.next.to_be_bytes().to_vec(),
            });
            self.next += 1;
        }
    }

    /// Holds `count` events for `next_event`.
    pub(super) fn raise(&mut self, count: usize) {
        self.events.extend((0..count).map(|_| Event::Reset {
            peer: RING.parse().unwrap(),
        }));
    }
}

impl crate::role::sealed::Sealed for Probe {}

impl Role for Probe {
    fn on_message(&mut self, from: SocketAddr, _: &[u8], _: Instant) {
        if self.echoes {
            self.events.push_back(Event::Reset { peer: from });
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
    fn dropped(&self) -> Losses {
        Losses::lost(self.lost)
    }
    fn deadline(&self) -> Option<Instant> {
        self.due
    }
    fn power_down(&mut self, _: Instant) {}
}

fn queued(count: u32) -> Locked<Probe> {
    let mut endpoint = Probe::new();
    endpoint.queue(count);
    Locked {
        endpoint,
        refused: Losses::ZERO,
    }
}

#[test]
fn the_datagrams_are_sent_in_the_order_the_endpoint_queued_them() {
    let mut locked = queued(4);
    let mut sent = Vec::new();
    locked
        .send_all(|t| {
            sent.push(t.datagram[3]);
            Ok(())
        })
        .unwrap();
    assert_eq!(sent, [0, 1, 2, 3]);
    assert_eq!(locked.refused, Losses::ZERO);
}

#[test]
fn a_datagram_refused_for_its_destination_is_counted_and_the_rest_still_go() {
    let mut locked = queued(5);
    let mut sent = Vec::new();
    locked
        .send_all(|t| match t.datagram[3] {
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
            tried.push(t.datagram[3]);
            if t.datagram[3] == 1 {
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
    NetworkLink::over(socket, Probe::new())
}

/// The zero-length datagrams from the link's own port waiting in its socket.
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
