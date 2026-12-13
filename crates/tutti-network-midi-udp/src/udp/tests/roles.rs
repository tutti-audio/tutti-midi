//! The link over endpoints that misbehave on purpose: a panic, a flood of events, a clock that
//! fires, datagrams numbered under the lock. `Role` is sealed, so only the crate's own tests
//! implement it.

use std::collections::VecDeque;
use std::time::Duration;

use futures_core::Stream;
use futures_lite::StreamExt;
use tutti_network_midi::Event;
use tutti_ump::Instant;
use tutti_units::Losses;

use super::super::{NetworkEvents, NetworkLink};
use crate::Role;
use block_on::block_on_within;

#[path = "../../../tests/network/block_on.rs"]
mod block_on;

/// The longest the test loops block in one read.
const LONGEST_WAIT: Duration = Duration::from_millis(100);

/// The shortest the test loops block in one read.
const SHORTEST_WAIT: Duration = Duration::from_millis(1);

/// A hang guard: a wait that ends in time never reaches it.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// The next event of `link` that `want` takes, skipping the others.
fn next_event<E: Role + Send + 'static, T>(
    events: &mut NetworkEvents<E>,
    mut want: impl FnMut(&Event) -> Option<T>,
) -> T {
    loop {
        let event = block_on_within(events.next(), HANG_GUARD)
            .expect("an event within the hang guard")
            .expect("the socket task is running");
        if let Some(found) = want(&event) {
            return found;
        }
    }
}

/// Binds a link over `endpoint` on loopback and runs its loop on a thread.
fn linked<E: Role + Send + 'static>(endpoint: E) -> (NetworkLink<E>, NetworkEvents<E>) {
    let (link, socket_loop, events) =
        NetworkLink::over(std::net::UdpSocket::bind("127.0.0.1:0").unwrap(), endpoint).unwrap();
    std::thread::spawn(move || socket_loop.run(LONGEST_WAIT, SHORTEST_WAIT));
    (link, events)
}

/// A [`Role`] whose `on_message` panics: its socket task ends.
#[derive(Debug)]
struct Panics;

impl crate::role::sealed::Sealed for Panics {}

impl Role for Panics {
    fn on_message(&mut self, _: std::net::SocketAddr, _: &[u8], _: Instant) {
        panic!("the endpoint refuses every datagram");
    }
    fn on_timeout(&mut self, _: Instant) {}
    fn next_transmit(&mut self) -> Option<tutti_network_midi::Transmit> {
        None
    }
    fn next_event(&mut self) -> Option<Event> {
        None
    }
    fn dropped(&self) -> Losses {
        Losses::ZERO
    }
    fn deadline(&self) -> Option<Instant> {
        None
    }
    fn close_all(&mut self, _: Instant) {}
}

/// A stream whose link's socket task has ended yields `None`, and `None`
/// again, with the cause in `error`.
#[test]
fn a_stream_whose_task_ended_yields_none_and_keeps_yielding_none() {
    let (link, mut events) = linked(Panics);
    assert!(link.error().is_none(), "the task is running");
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .send_to(b"x", link.local_addr().unwrap())
        .unwrap();
    assert_eq!(block_on_within(events.next(), HANG_GUARD), Some(None));
    assert_eq!(block_on_within(events.next(), HANG_GUARD), Some(None));
    assert!(link.error().is_some());
}

/// A [`Role`] that yields `owed` events, one per `next_event`, and reports `lost` as
/// its losses.
#[derive(Debug, Default)]
struct Flood {
    owed: usize,
    lost: u64,
}

impl crate::role::sealed::Sealed for Flood {}

impl Role for Flood {
    fn on_message(&mut self, _: std::net::SocketAddr, _: &[u8], _: Instant) {}
    fn on_timeout(&mut self, _: Instant) {}
    fn next_transmit(&mut self) -> Option<tutti_network_midi::Transmit> {
        None
    }
    fn next_event(&mut self) -> Option<Event> {
        self.owed = self.owed.checked_sub(1)?;
        Some(Event::Reset {
            peer: "127.0.0.1:9".parse().unwrap(),
        })
    }
    fn dropped(&self) -> Losses {
        Losses::lost(self.lost)
    }
    fn deadline(&self) -> Option<Instant> {
        None
    }
    fn close_all(&mut self, _: Instant) {}
}

/// The link keeps no queue of its own: every event the endpoint yields is read, however many,
/// and the losses are the endpoint's alone (the cap that drops an event is the endpoint's,
/// given at its construction); 8192 is more than any cap a test endpoint is given.
#[test]
fn the_link_adds_no_cap_and_no_losses_to_the_endpoints() {
    let (link, _events) = linked(Flood::default());
    let events = 8192;
    link.with(|flood, _| {
        flood.owed = events;
        flood.lost = 7;
    });
    assert_eq!(link.pending().count(), events);
    assert_eq!(link.dropped(), Losses::lost(7));
}

/// A [`Role`] that reports each datagram it is given as a `Reset`
/// from the sender, and wants the clock at once when told to.
#[derive(Debug, Default)]
struct Echo {
    due: Option<Instant>,
    heard: VecDeque<Event>,
}

impl crate::role::sealed::Sealed for Echo {}

impl Role for Echo {
    fn on_message(&mut self, from: std::net::SocketAddr, _: &[u8], _: Instant) {
        self.heard.push_back(Event::Reset { peer: from });
    }
    fn on_timeout(&mut self, _: Instant) {
        self.due = None;
    }
    fn next_transmit(&mut self) -> Option<tutti_network_midi::Transmit> {
        None
    }
    fn next_event(&mut self) -> Option<Event> {
        self.heard.pop_front()
    }
    fn dropped(&self) -> Losses {
        Losses::ZERO
    }
    fn deadline(&self) -> Option<Instant> {
        self.due
    }
    fn close_all(&mut self, _: Instant) {}
}

/// A zero-length datagram from another port reaches the endpoint; the link's
/// own poke, which a deadline set through `with` sends, does not.
#[test]
fn a_zero_length_datagram_from_another_port_reaches_the_endpoint_but_the_pokes_do_not() {
    let (link, mut events) = linked(Echo::default());
    let to = link.local_addr().unwrap();
    let other = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let other_addr = other.local_addr().unwrap();
    let from_other = |event: &Event| match event {
        Event::Reset { peer } => Some(*peer),
        _ => None,
    };

    other.send_to(&[], to).unwrap();
    assert_eq!(next_event(&mut events, from_other), other_addr);

    // The poke goes out inside `with`, before the next datagram is sent, and
    // loopback keeps their order: were the poke fed to the endpoint, its
    // event would come first.
    link.with(|echo, now| echo.due = Some(now));
    other.send_to(b"x", to).unwrap();
    assert_eq!(next_event(&mut events, from_other), other_addr);
}

/// A [`Role`] that reports a `Reset` when its deadline passes.
#[derive(Debug, Default)]
struct Alarm {
    due: Option<Instant>,
    rang: VecDeque<Event>,
}

impl crate::role::sealed::Sealed for Alarm {}

impl Role for Alarm {
    fn on_message(&mut self, _: std::net::SocketAddr, _: &[u8], _: Instant) {}
    fn on_timeout(&mut self, now: Instant) {
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
            self.rang.push_back(Event::Reset {
                peer: "127.0.0.1:9".parse().unwrap(),
            });
        }
    }
    fn next_transmit(&mut self) -> Option<tutti_network_midi::Transmit> {
        None
    }
    fn next_event(&mut self) -> Option<Event> {
        self.rang.pop_front()
    }
    fn dropped(&self) -> Losses {
        Losses::ZERO
    }
    fn deadline(&self) -> Option<Instant> {
        self.due
    }
    fn close_all(&mut self, _: Instant) {}
}

/// An event an endpoint raises when its deadline passes, with no datagram, wakes the stream that
/// waits for it.
#[test]
fn a_deadline_that_passes_wakes_the_waiting_stream() {
    let (link, mut events) = linked(Alarm::default());
    link.with(|alarm, now| alarm.due = Some(now + Duration::from_millis(30)));
    let peer = next_event(&mut events, |e| match e {
        Event::Reset { peer } => Some(*peer),
        _ => None,
    });
    assert_eq!(peer, "127.0.0.1:9".parse().unwrap());
}

/// A [`Role`] that queues numbered datagrams for one peer, the number counted under
/// the link's lock.
#[derive(Debug)]
struct Numbered {
    to: std::net::SocketAddr,
    next: u32,
    queued: VecDeque<tutti_network_midi::Transmit>,
}

impl Numbered {
    fn queue(&mut self, count: u32) {
        for _ in 0..count {
            self.queued.push_back(tutti_network_midi::Transmit {
                to: self.to,
                datagram: self.next.to_be_bytes().to_vec(),
            });
            self.next += 1;
        }
    }
}

impl crate::role::sealed::Sealed for Numbered {}

impl Role for Numbered {
    fn on_message(&mut self, _: std::net::SocketAddr, _: &[u8], _: Instant) {}
    fn on_timeout(&mut self, _: Instant) {}
    fn next_transmit(&mut self) -> Option<tutti_network_midi::Transmit> {
        self.queued.pop_front()
    }
    fn next_event(&mut self) -> Option<Event> {
        None
    }
    fn dropped(&self) -> Losses {
        Losses::ZERO
    }
    fn deadline(&self) -> Option<Instant> {
        None
    }
    fn close_all(&mut self, _: Instant) {}
}

/// Datagrams queued by calls of several threads reach the socket in the order the endpoint queued
/// them, though each call sends after the link's lock is released. Loopback may drop a datagram
/// from a full receive buffer, never reorder one from a single socket, so what arrives is
/// strictly increasing.
#[test]
fn datagrams_queued_by_concurrent_calls_are_sent_in_the_order_they_were_queued() {
    const THREADS: u32 = 4;
    const CALLS: u32 = 300;
    let receiver = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let endpoint = Numbered {
        to: receiver.local_addr().unwrap(),
        next: 0,
        queued: VecDeque::new(),
    };
    let link = std::sync::Arc::new(linked(endpoint).0);
    let senders: Vec<_> = (0..THREADS)
        .map(|thread| {
            let link = link.clone();
            std::thread::spawn(move || {
                for call in 0..CALLS {
                    // One to three datagrams a call, so calls differ in size.
                    link.with(|e, _| e.queue(1 + (call + thread) % 3));
                }
            })
        })
        .collect();
    for sender in senders {
        sender.join().unwrap();
    }
    // Every call has returned, so every datagram it sent is already in the receive buffer.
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

/// A waker that counts its wakes.
struct Counting(std::sync::atomic::AtomicUsize);

impl std::task::Wake for Counting {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// An event queued after the stream went `Pending` wakes the waker it left, once, and the next poll
/// yields the event.
#[test]
fn an_event_queued_after_the_stream_went_pending_wakes_it() {
    use std::sync::atomic::Ordering::SeqCst;
    use std::task::{Context, Poll, Waker};

    let (link, socket_loop, mut events) = NetworkLink::over(
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
        Flood::default(),
    )
    .unwrap();
    // The loop is held, unrun: dropping it would end the stream.
    let counter = std::sync::Arc::new(Counting(std::sync::atomic::AtomicUsize::new(0)));
    let waker = Waker::from(counter.clone());
    let mut cx = Context::from_waker(&waker);
    assert!(
        std::pin::Pin::new(&mut events)
            .poll_next(&mut cx)
            .is_pending()
    );
    assert_eq!(counter.0.load(SeqCst), 0);

    link.with(|flood, _| flood.owed = 1);
    assert_eq!(
        counter.0.load(SeqCst),
        1,
        "queuing the event woke the stream"
    );
    assert!(matches!(
        std::pin::Pin::new(&mut events).poll_next(&mut cx),
        Poll::Ready(Some(Event::Reset { .. }))
    ));
    drop(socket_loop);
}

/// A stream dropped while `Pending` releases its waker: the only clone left is the caller's.
#[test]
fn a_dropped_stream_leaves_no_waker_behind() {
    use std::task::{Context, Waker};

    let (link, socket_loop, mut events) = NetworkLink::over(
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
        Flood::default(),
    )
    .unwrap();
    let counter = std::sync::Arc::new(Counting(std::sync::atomic::AtomicUsize::new(0)));
    let waker = Waker::from(counter.clone());
    let mut cx = Context::from_waker(&waker);
    assert!(
        std::pin::Pin::new(&mut events)
            .poll_next(&mut cx)
            .is_pending()
    );
    assert_eq!(
        std::sync::Arc::strong_count(&counter),
        3,
        "the stream holds one"
    );
    drop(events);
    assert_eq!(
        std::sync::Arc::strong_count(&counter),
        2,
        "the stream's was dropped"
    );
    drop((link, socket_loop));
}

/// A waker that reads the link when it is woken or dropped: either, run under the link's lock,
/// would lock it again on the same thread.
struct ReadsTheLink {
    link: std::sync::Weak<NetworkLink<Flood>>,
    done: std::sync::mpsc::Sender<&'static str>,
}

impl ReadsTheLink {
    fn read(&self, what: &'static str) {
        if let Some(link) = self.link.upgrade() {
            let _ = link.error();
            let _ = self.done.send(what);
        }
    }
}

impl std::task::Wake for ReadsTheLink {
    fn wake(self: std::sync::Arc<Self>) {
        self.read("woken");
    }
}

impl Drop for ReadsTheLink {
    fn drop(&mut self) {
        self.read("dropped");
    }
}

/// The stream's waker is replaced, woken and dropped with no lock of the link held: a waker
/// whose code locks the link again completes each time. Run under the lock, it would deadlock,
/// which the hang guard turns into a failure.
#[test]
fn a_waker_runs_with_no_lock_of_the_link_held() {
    use std::sync::{Arc, Weak, mpsc};
    use std::task::{Context, Poll, Waker};

    let (link, socket_loop, events) = NetworkLink::over(
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
        Flood::default(),
    )
    .unwrap();
    let link = Arc::new(link);
    let (done, said) = mpsc::channel();
    let driver = {
        let link = Arc::clone(&link);
        std::thread::spawn(move || {
            let mut events = events;
            let weak = Arc::downgrade(&link);
            let reads = |weak: &Weak<NetworkLink<Flood>>| {
                Waker::from(Arc::new(ReadsTheLink {
                    link: weak.clone(),
                    done: done.clone(),
                }))
            };
            let mut poll = |waker: Waker| {
                let mut cx = Context::from_waker(&waker);
                std::pin::Pin::new(&mut events).poll_next(&mut cx)
            };
            // Each waker's last clone is the stream's once `poll` returns.
            assert!(poll(reads(&weak)).is_pending());
            // Replaced: the first waker is dropped.
            assert!(poll(reads(&weak)).is_pending());
            // Woken: the second waker, by an event queued after the stream went Pending, and
            // dropped after its wake.
            link.with(|flood, _| flood.owed = 1);
            assert!(matches!(poll(reads(&weak)), Poll::Ready(Some(_))));
            // Forgotten: the fourth waker goes with the stream.
            assert!(poll(reads(&weak)).is_pending());
            drop(poll);
            drop(events);
        })
    };
    let mut heard = Vec::new();
    while heard.len() < 5 {
        match said.recv_timeout(HANG_GUARD) {
            Ok(what) => heard.push(what),
            Err(error) => {
                // The driver holds the link's lock for good: dropping the link would wait on it.
                std::mem::forget((link, socket_loop));
                panic!("a waker did not complete ({error}): {heard:?}");
            }
        }
    }
    driver.join().unwrap();
    heard.sort_unstable();
    assert_eq!(
        heard,
        ["dropped", "dropped", "dropped", "dropped", "woken"],
        "four wakers dropped and one woken"
    );
    drop((link, socket_loop));
}
