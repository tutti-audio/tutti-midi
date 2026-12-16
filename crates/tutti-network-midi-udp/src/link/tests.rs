use super::*;
use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;
use tutti_network_midi::session::SendError;
use tutti_network_midi::{Event, Transmit};
use tutti_ump::{Instant, Ump};
use tutti_units::Losses;

use super::state::{Locked, Settings, Waits};
use crate::Role;
use crate::link::Clock;

mod arrival;
mod notify;
mod rig;
mod scheduled;
mod sending;
mod thread;

/// A MIDI 2.0 Note On at full velocity on the first channel of the first Group.
pub(super) fn note_on(note: u8) -> Ump {
    tutti_midi_testing::note_on(tutti_ump::midi1::MidiChannel::new(0).unwrap(), note, 0xFFFF)
}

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
    /// The peer it has a Session with, which keeps a closed link's thread running.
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

    /// Queues `event` for `next_event`.
    pub(super) fn push_event(&mut self, event: Event) {
        self.events.push_back(event);
    }

    /// Queues `count` events for `next_event`.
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

/// The most UMP packets the links of the tests keep for `send_at`.
pub(super) const SCHEDULED: usize = 8;

/// The most events the links of the tests queue for `next_event`.
pub(super) const EVENTS: usize = 4;

/// A link over a loopback socket with no thread, so what `wake_thread` sends stays in the
/// socket's queue for the test to count.
fn unrun() -> NetworkLink<Probe> {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    NetworkLink::over(socket, Clock::new(), Probe::new(), settings(None))
}

/// The waits of the links the tests make.
pub(super) const WAITS: Waits = Waits {
    max: Duration::from_millis(100),
    min: Duration::from_millis(1),
};

/// The settings of the links the tests make, with `notify` as their hook.
pub(super) fn settings(notify: Option<Notify>) -> Settings {
    Settings {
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

fn note(n: u32) -> Ump {
    note_on(u8::try_from(n).unwrap())
}

fn at(micros: u64) -> Instant {
    Instant::from_micros(micros)
}
