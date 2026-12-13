//! Two `NetworkLink`s over loopback: the round-trip latency of one UMP and the datagrams per
//! second, at a realistic MIDI rate and at saturation. Run with
//! `cargo bench -p tutti-network-midi-udp`; it prints the figures and asserts nothing.
//!
//! The client sends a UMP, the host's thread echoes it, and the client reads it back. A round trip
//! is timed from the `with` call that sends to the stream yielding the echo, so it includes the
//! socket loops' wake-ups and the wakers. A datagram is counted where an endpoint hands it out
//! for sending, on both links.

use futures_lite::{StreamExt, future::block_on};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tutti_network_midi::{Client, Credentials, EndpointIdentity, Event, Host, Transmit};
use tutti_network_midi_udp::{NetworkLink, OsNonceSource, Role};
use tutti_ump::Ump;
use tutti_ump::stream::{EndpointName, ProductInstanceId};
use tutti_units::Losses;

#[path = "../tests/network/figures.rs"]
mod figures;
use figures::{client, host_config};

/// An endpoint that counts the datagrams it hands out.
struct Counted<E> {
    inner: E,
    datagrams: Arc<AtomicU64>,
}

impl<E: Role> Role for Counted<E> {
    fn on_message(&mut self, from: SocketAddr, datagram: &[u8], now: web_time::Instant) {
        self.inner.on_message(from, datagram, now);
    }
    fn on_timeout(&mut self, now: web_time::Instant) {
        self.inner.on_timeout(now);
    }
    fn poll_transmit(&mut self) -> Option<Transmit> {
        let transmit = self.inner.poll_transmit();
        if transmit.is_some() {
            self.datagrams.fetch_add(1, Ordering::Relaxed);
        }
        transmit
    }
    fn poll_event(&mut self) -> Option<Event> {
        self.inner.poll_event()
    }
    fn dropped(&self) -> Losses {
        self.inner.dropped()
    }
    fn deadline(&self) -> Option<web_time::Instant> {
        self.inner.deadline()
    }
    fn close_all(&mut self, now: web_time::Instant) {
        self.inner.close_all(now);
    }
}

fn identity(name: &str, id: &str) -> EndpointIdentity {
    EndpointIdentity::new(
        EndpointName::new(name).unwrap(),
        ProductInstanceId::new(id).unwrap(),
    )
    .unwrap()
}

fn note_on(note: u8) -> Ump {
    Ump::masked([0x4090_0000 | (u32::from(note) << 8), 0x8000_0000, 0, 0])
}

/// The next UMP of `link`, skipping the other events; `None` once the stream ends.
fn next_ump<E: Role + Send + 'static>(link: &NetworkLink<E>) -> Option<Ump> {
    let mut events = link.events();
    block_on(async {
        loop {
            match events.next().await? {
                Event::Ump { packet, .. } => return Some(packet),
                Event::Closed { .. } => return None,
                _ => {}
            }
        }
    })
}

/// A Host and a Client with an established Session, the Host echoing every UMP.
struct Pair {
    client: NetworkLink<Counted<Client>>,
    host_datagrams: Arc<AtomicU64>,
    client_datagrams: Arc<AtomicU64>,
    echo: Option<std::thread::JoinHandle<()>>,
}

impl Pair {
    fn new() -> Self {
        let host_datagrams = Arc::new(AtomicU64::new(0));
        let client_datagrams = Arc::new(AtomicU64::new(0));
        let host = Counted {
            inner: Host::new(host_config(identity("Studio", "HOST-1")), OsNonceSource),
            datagrams: host_datagrams.clone(),
        };
        let (host, host_loop) = NetworkLink::bind("127.0.0.1:0", host).unwrap();
        std::thread::spawn(move || host_loop.run());
        let host_addr = host.local_addr().unwrap();
        let client = Counted {
            inner: client(
                identity("Laptop", "CLIENT-1"),
                Credentials::none(),
                host_addr,
                web_time::Instant::now(),
            ),
            datagrams: client_datagrams.clone(),
        };
        let (client, client_loop) = NetworkLink::bind("127.0.0.1:0", client).unwrap();
        std::thread::spawn(move || client_loop.run());
        let client_addr = client.local_addr().unwrap();
        client.with(|c, now| c.inner.connect(now));
        let mut events = client.events();
        while !matches!(block_on(events.next()), Some(Event::Established { .. })) {}
        drop(events);

        let echo = std::thread::spawn(move || {
            while let Some(packet) = next_ump(&host) {
                // The client's Bye may land first, with echoes still in flight.
                if host
                    .with(|h, now| h.inner.send(now, client_addr, &[packet]))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            client,
            host_datagrams,
            client_datagrams,
            echo: Some(echo),
        }
    }

    fn datagrams(&self) -> u64 {
        self.host_datagrams.load(Ordering::Relaxed) + self.client_datagrams.load(Ordering::Relaxed)
    }

    fn send(&self, packet: Ump) {
        self.client
            .with(|c, now| c.inner.send(now, &[packet]))
            .unwrap();
    }

    /// Ends the Session; the echo thread leaves on the Bye.
    fn finish(mut self) {
        self.client.with(|c, now| {
            c.inner
                .close(now, tutti_network_midi::ByeReason::UserTerminated)
        });
        if let Some(echo) = self.echo.take() {
            let _ = echo.join();
        }
    }
}

struct Figures {
    median: Duration,
    p99: Duration,
    round_trips: usize,
    datagrams: u64,
    seconds: f64,
}

impl Figures {
    fn print(&self, name: &str) {
        println!(
            "{name:<34} rtt median {:>9.1?}  p99 {:>9.1?}  {:>8.0} round trips/s  {:>8.0} datagrams/s  ({} round trips, {:.2} s)",
            self.median,
            self.p99,
            self.round_trips as f64 / self.seconds,
            self.datagrams as f64 / self.seconds,
            self.round_trips,
            self.seconds,
        );
    }
}

fn figures(mut rtts: Vec<Duration>, datagrams: u64, elapsed: Duration) -> Figures {
    rtts.sort_unstable();
    Figures {
        median: rtts[rtts.len() / 2],
        p99: rtts[rtts.len() * 99 / 100],
        round_trips: rtts.len(),
        datagrams,
        seconds: elapsed.as_secs_f64(),
    }
}

/// One UMP in flight at a time, started every `period` (a busy MIDI stream is about a thousand
/// messages a second), or back to back for `None`.
fn ping_pong(period: Option<Duration>, run_for: Duration) -> Figures {
    let pair = Pair::new();
    for note in 0..200 {
        pair.send(note_on(note % 128));
        next_ump(&pair.client).unwrap();
    }
    let (start, before) = (Instant::now(), pair.datagrams());
    let mut rtts = Vec::new();
    let mut next = start;
    while start.elapsed() < run_for {
        if let Some(period) = period {
            next += period;
            while Instant::now() < next {
                std::thread::sleep(Duration::from_micros(50));
            }
        }
        let sent = Instant::now();
        pair.send(note_on(60));
        next_ump(&pair.client).unwrap();
        rtts.push(sent.elapsed());
    }
    let elapsed = start.elapsed();
    let datagrams = pair.datagrams() - before;
    pair.finish();
    figures(rtts, datagrams, elapsed)
}

/// `window` UMPs in flight at once: each echo sends the next.
fn pipelined(window: usize, run_for: Duration) -> Figures {
    let pair = Pair::new();
    for _ in 0..window {
        pair.send(note_on(60));
    }
    let mut sent_at = std::collections::VecDeque::new();
    let (start, before) = (Instant::now(), pair.datagrams());
    sent_at.extend(std::iter::repeat_n(start, window));
    let mut rtts = Vec::new();
    while start.elapsed() < run_for {
        next_ump(&pair.client).unwrap();
        rtts.push(sent_at.pop_front().unwrap().elapsed());
        sent_at.push_back(Instant::now());
        pair.send(note_on(60));
    }
    let elapsed = start.elapsed();
    let datagrams = pair.datagrams() - before;
    pair.finish();
    figures(rtts, datagrams, elapsed)
}

/// What one `Transmit`'s `datagram: Vec<u8>` costs the endpoint: an allocation and a free of a
/// datagram that carries one UMP, which a `poll_transmit` that filled a buffer of the caller's
/// would not pay.
fn datagram_allocation() {
    const ROUNDS: u32 = 2_000_000;
    let payload = [7u8; 40];
    let start = Instant::now();
    for _ in 0..ROUNDS {
        let datagram = std::hint::black_box(payload.to_vec());
        std::hint::black_box(&datagram);
    }
    let per = start.elapsed() / ROUNDS;
    println!("one 40 byte datagram Vec: allocate and free {per:.1?}");
}

fn main() {
    println!("two NetworkLinks over 127.0.0.1, UMP echoed by the host");
    ping_pong(Some(Duration::from_millis(1)), Duration::from_secs(4))
        .print("realistic: 1 UMP every 1 ms");
    ping_pong(None, Duration::from_secs(3)).print("saturated: 1 in flight");
    pipelined(16, Duration::from_secs(3)).print("saturated: 16 in flight");
    datagram_allocation();
}
