//! Two `NetworkLink`s over loopback: the round-trip latency of one UMP and the UDP packets per
//! second, at a realistic MIDI rate and at saturation. Run with
//! `cargo bench -p tutti-network-midi-udp`; it prints the figures and asserts nothing.
//!
//! The client sends a UMP, the host's thread echoes it, and the client reads it back. A round trip
//! is timed from the `with` call that sends to `next_event` yielding the echo, so it includes the
//! socket loops' wake-ups and the polling. A UDP packet is counted where a relay between the two
//! sockets forwards it, one way or the other.

use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tutti_network_midi::{Client, EndpointIdentity, Event};
use tutti_network_midi_udp::{NetworkLink, Role};
use tutti_ump::Ump;
use tutti_ump::stream::{EndpointName, ProductInstanceId};

#[path = "../tests/network/figures.rs"]
mod figures;
use figures::builder;

/// A relay between a client and a host that counts every UDP packet it forwards: the client sends
/// to the returned front address, and the host sees the UDP packets come from the returned back
/// address, which is where it replies to.
fn relay(host: SocketAddr, udp_packets: Arc<AtomicU64>) -> (SocketAddr, SocketAddr) {
    let front = UdpSocket::bind("127.0.0.1:0").unwrap();
    let back = UdpSocket::bind("127.0.0.1:0").unwrap();
    let (front_addr, back_addr) = (front.local_addr().unwrap(), back.local_addr().unwrap());
    let client = Arc::new(std::sync::OnceLock::new());
    let (front_in, back_out) = (front.try_clone().unwrap(), back.try_clone().unwrap());
    let (to_host, seen) = (udp_packets.clone(), client.clone());
    std::thread::spawn(move || {
        let mut buffer = [0u8; 2048];
        while let Ok((len, from)) = front_in.recv_from(&mut buffer) {
            let _ = seen.set(from);
            to_host.fetch_add(1, Ordering::Relaxed);
            let _ = back_out.send_to(&buffer[..len], host);
        }
    });
    std::thread::spawn(move || {
        let mut buffer = [0u8; 2048];
        while let Ok((len, _)) = back.recv_from(&mut buffer) {
            if let Some(&client) = client.get() {
                udp_packets.fetch_add(1, Ordering::Relaxed);
                let _ = front.send_to(&buffer[..len], client);
            }
        }
    });
    (front_addr, back_addr)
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

/// The next UMP of `link`, skipping the other events; `None` once the Session closes.
fn next_ump<E: Role + Send + 'static>(link: &NetworkLink<E>) -> Option<Ump> {
    loop {
        match link.next_event() {
            Some(Event::Ump { packet, .. }) => return Some(packet),
            Some(Event::Closed { .. }) => return None,
            Some(_) => {}
            None => std::thread::yield_now(),
        }
    }
}

/// A Host and a Client with an established Session, the Host echoing every UMP.
struct Pair {
    client: NetworkLink<Client>,
    udp_packets: Arc<AtomicU64>,
    echo: Option<std::thread::JoinHandle<()>>,
}

impl Pair {
    fn new() -> Self {
        let udp_packets = Arc::new(AtomicU64::new(0));
        let (host, host_loop) = builder()
            .host("127.0.0.1:0".parse().unwrap(), identity("Studio", "HOST-1"))
            .unwrap();
        std::thread::spawn(move || host_loop.run());
        let (front, client_addr) = relay(host.local_addr().unwrap(), udp_packets.clone());
        let (client, client_loop) = builder()
            .connect(front, identity("Laptop", "CLIENT-1"))
            .unwrap();
        std::thread::spawn(move || client_loop.run());
        while !matches!(client.next_event(), Some(Event::Established { .. })) {
            std::thread::yield_now();
        }

        let echo = std::thread::spawn(move || {
            while let Some(packet) = next_ump(&host) {
                // The client's Bye may land first, with echoes still in flight.
                if host.send(client_addr, &[packet]).is_err() {
                    break;
                }
            }
        });
        Self {
            client,
            udp_packets,
            echo: Some(echo),
        }
    }

    fn udp_packets(&self) -> u64 {
        self.udp_packets.load(Ordering::Relaxed)
    }

    fn send(&self, packet: Ump) {
        self.client.send(&[packet]).unwrap();
    }

    /// Ends the Session; the echo thread leaves on the Bye.
    fn finish(mut self) {
        self.client
            .with(|c, now| c.close(now, tutti_network_midi::bye::Reason::UserTerminatedSession))
            .unwrap();
        if let Some(echo) = self.echo.take() {
            let _ = echo.join();
        }
    }
}

struct Figures {
    median: Duration,
    p99: Duration,
    round_trips: usize,
    udp_packets: u64,
    seconds: f64,
}

impl Figures {
    fn print(&self, name: &str) {
        println!(
            "{name:<34} rtt median {:>9.1?}  p99 {:>9.1?}  {:>8.0} round trips/s  {:>8.0} udp_packets/s  ({} round trips, {:.2} s)",
            self.median,
            self.p99,
            self.round_trips as f64 / self.seconds,
            self.udp_packets as f64 / self.seconds,
            self.round_trips,
            self.seconds,
        );
    }
}

fn figures(mut rtts: Vec<Duration>, udp_packets: u64, elapsed: Duration) -> Figures {
    rtts.sort_unstable();
    Figures {
        median: rtts[rtts.len() / 2],
        p99: rtts[rtts.len() * 99 / 100],
        round_trips: rtts.len(),
        udp_packets,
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
    let (start, before) = (Instant::now(), pair.udp_packets());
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
    let udp_packets = pair.udp_packets() - before;
    pair.finish();
    figures(rtts, udp_packets, elapsed)
}

/// `window` UMPs in flight at once: each echo sends the next.
fn pipelined(window: usize, run_for: Duration) -> Figures {
    let pair = Pair::new();
    for _ in 0..window {
        pair.send(note_on(60));
    }
    let mut sent_at = std::collections::VecDeque::new();
    let (start, before) = (Instant::now(), pair.udp_packets());
    sent_at.extend(std::iter::repeat_n(start, window));
    let mut rtts = Vec::new();
    while start.elapsed() < run_for {
        next_ump(&pair.client).unwrap();
        rtts.push(sent_at.pop_front().unwrap().elapsed());
        sent_at.push_back(Instant::now());
        pair.send(note_on(60));
    }
    let elapsed = start.elapsed();
    let udp_packets = pair.udp_packets() - before;
    pair.finish();
    figures(rtts, udp_packets, elapsed)
}

/// What one `Transmit`'s `UDP packet: Vec<u8>` costs the endpoint: an allocation and a free of a
/// UDP packet that carries one UMP, which a `next_transmit` that filled a buffer of the caller's
/// would not pay.
fn udp_packet_allocation() {
    const ROUNDS: u32 = 2_000_000;
    let payload = [7u8; 40];
    let start = Instant::now();
    for _ in 0..ROUNDS {
        let udp_packet = std::hint::black_box(payload.to_vec());
        std::hint::black_box(&udp_packet);
    }
    let per = start.elapsed() / ROUNDS;
    println!("one 40 byte udp_packet Vec: allocate and free {per:.1?}");
}

fn main() {
    println!("two NetworkLinks over 127.0.0.1, UMP echoed by the host");
    ping_pong(Some(Duration::from_millis(1)), Duration::from_secs(4))
        .print("realistic: 1 UMP every 1 ms");
    ping_pong(None, Duration::from_secs(3)).print("saturated: 1 in flight");
    pipelined(16, Duration::from_secs(3)).print("saturated: 16 in flight");
    udp_packet_allocation();
}
