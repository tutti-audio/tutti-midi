//! Links over real UDP sockets on the loopback interface.

use std::collections::VecDeque;
use std::time::Duration;

use futures_lite::StreamExt;
use tutti_midi_test_support::block_on_within;
use tutti_ump::Field;
use tutti_units::Losses;
use web_time::Instant;

use tutti_midi_network::{
    Admission, AuthMethods, ByeReason, Client, Command, Commands, Credentials, DatagramBuilder,
    EndedBy, EndpointIdentity, Event, Host, HostConfig, Invitation, NetworkEndpoint, SessionState,
};
use tutti_midi_network_udp::{
    LinkLoop, MAX_QUEUED_EVENTS, NetworkLink, OsNonceSource, host_config,
};

use crate::sim::{identity, note_on};

/// A hang guard: a wait that ends in time never reaches it.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// Runs `socket_loop` on a thread of its own, as an application does.
fn run_on_thread<E: NetworkEndpoint + Send + 'static>(
    socket_loop: LinkLoop<E>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || socket_loop.run())
}

/// Binds a link over `endpoint` on loopback and runs its loop on a thread.
fn linked<E: NetworkEndpoint + Send + 'static>(endpoint: E) -> NetworkLink<E> {
    let (link, socket_loop) = NetworkLink::bind("127.0.0.1:0", endpoint).unwrap();
    run_on_thread(socket_loop);
    link
}

/// The next event of `link` that `want` takes, skipping the others.
fn next_event<E: NetworkEndpoint + Send + 'static, T>(
    link: &NetworkLink<E>,
    mut want: impl FnMut(&Event) -> Option<T>,
) -> T {
    let mut events = link.events();
    loop {
        let event = block_on_within(events.next(), HANG_GUARD)
            .expect("an event within the hang guard")
            .expect("the socket task is running");
        if let Some(found) = want(&event) {
            return found;
        }
    }
}

fn established<E: NetworkEndpoint + Send + 'static>(link: &NetworkLink<E>) -> EndpointIdentity {
    next_event(link, |e| match e {
        Event::Established { remote, .. } => Some(*remote),
        _ => None,
    })
}

fn host(config: HostConfig) -> NetworkLink<Host> {
    linked(Host::new(config, OsNonceSource))
}

/// A Client link that has invited the Host at `host`.
fn client(identity: EndpointIdentity, host: std::net::SocketAddr) -> NetworkLink<Client> {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let client =
        tutti_midi_network_udp::client(identity, Credentials::none(), host, Instant::now());
    let (link, socket_loop) = NetworkLink::new(socket, client).unwrap();
    run_on_thread(socket_loop);
    link.with(|c, now| c.connect(now));
    link
}

/// An invitation to a confirming Host reaches the application as a Confirm
/// event, the application's accept establishes the Session at both ends, UMP
/// arrives once and in order each way, and a Bye ends it at both.
/// Spec: m2-124/6.4#1, m2-124/6.5#1, m2-124/6.16#1, m2-124/2.2#1, m2-124/3.3#1
#[test]
fn a_session_runs_over_two_links_from_invitation_to_bye() {
    let mut config = host_config(identity("Studio", "HOST-1"));
    config = config.admission(Admission::Confirm);
    let host = host(config);
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    let client_addr = client.local_addr().unwrap();

    let (peer, remote) = next_event(&host, |e| match e {
        Event::Confirm { peer, remote } => Some((*peer, *remote)),
        _ => None,
    });
    assert_eq!(peer, client_addr);
    assert_eq!(remote, identity("Laptop", "CLIENT-1"));
    host.with(|h, now| h.accept(now, peer));
    assert_eq!(established(&host), identity("Laptop", "CLIENT-1"));
    assert_eq!(established(&client), identity("Studio", "HOST-1"));
    assert_eq!(client.with(|c, _| c.state()), SessionState::Established);

    // Client to host and back.
    let notes = [note_on(60), note_on(64), note_on(67)];
    client.with(|c, now| c.send(now, &notes)).unwrap();
    let heard: Vec<_> = (0..notes.len())
        .map(|_| {
            next_event(&host, |e| match e {
                Event::Ump { packet, .. } => Some(*packet),
                _ => None,
            })
        })
        .collect();
    assert_eq!(heard, notes, "UMPs arrive once and in order");
    host.with(|h, now| h.send(now, client_addr, &[note_on(72)]))
        .unwrap();
    let back = next_event(&client, |e| match e {
        Event::Ump { packet, .. } => Some(*packet),
        _ => None,
    });
    assert_eq!(back, note_on(72));

    client.with(|c, now| c.close(now, ByeReason::UserTerminated));
    let (ended_by, reason) = next_event(&host, |e| match e {
        Event::Closed {
            ended_by, reason, ..
        } => Some((*ended_by, *reason)),
        _ => None,
    });
    assert_eq!(
        (ended_by, reason),
        (EndedBy::Remote, Field::from(ByeReason::UserTerminated))
    );
    let (ended_by, _) = next_event(&client, |e| match e {
        Event::Closed {
            ended_by, reason, ..
        } => Some((*ended_by, *reason)),
        _ => None,
    });
    assert_eq!(ended_by, EndedBy::Local);
    assert_eq!(client.with(|c, _| c.state()), SessionState::Idle);
}

/// A device that serves a Client and is a Client of another Host at once,
/// each role on its own socket and both under one identity.
/// Spec: m2-124/9#1
#[test]
fn a_device_serves_a_client_and_is_a_client_of_another_host_on_two_ports() {
    let device = identity("Workbench", "DEV-1");
    let other_host = host(host_config(identity("Studio", "HOST-1")));
    let device_host = host(host_config(device));
    let device_client = client(device, other_host.local_addr().unwrap());
    let visitor = client(
        identity("Laptop", "CLIENT-1"),
        device_host.local_addr().unwrap(),
    );

    // The device's Client told the other Host the identity its own Host has.
    assert_eq!(established(&other_host), device);
    assert_eq!(established(&device_host), identity("Laptop", "CLIENT-1"));
    established(&device_client);
    established(&visitor);
    assert_eq!(
        device_client.with(|c, _| c.state()),
        SessionState::Established
    );
    assert_eq!(device_host.with(|h, _| h.session_count()), 1);
    assert_eq!(other_host.with(|h, _| h.session_count()), 1);
}

/// A device with two UMP Endpoints runs a Host for each, each with its own
/// port and name and the Product Instance Id they share.
/// Spec: m2-124/10#1, m2-124/3.2#5, m2-124/4.4#7, m2-124/10#2
#[test]
fn a_device_with_two_endpoints_runs_a_host_for_each_on_its_own_port_and_name() {
    let (keys, synth) = (identity("Keys", "DEV-1"), identity("Synth", "DEV-1"));
    let hosts = [keys, synth].map(|id| host(host_config(id)));
    let clients = hosts
        .each_ref()
        .map(|h| client(identity("Laptop", "CLIENT-1"), h.local_addr().unwrap()));
    for h in &hosts {
        established(h);
    }
    for c in &clients {
        established(c);
    }
    // Each Client learned the name of the Endpoint behind the port it chose.
    assert_eq!(clients[0].with(|c, _| c.remote()), Some(keys));
    assert_eq!(clients[1].with(|c, _| c.remote()), Some(synth));
    assert_eq!(hosts[0].with(|h, _| h.session_count()), 1);
    assert_eq!(hosts[1].with(|h, _| h.session_count()), 1);
}

/// A Host holds the one port it bound for as long as it lives: the address is
/// the same before and after a Session, and no other socket can take it.
/// Spec: m2-124/3.2#1
#[test]
fn a_host_holds_the_one_port_it_bound_for_its_whole_life() {
    let host = host(host_config(identity("Studio", "HOST-1")));
    let address = host.local_addr().unwrap();
    assert_ne!(address.port(), 0, "a dedicated, bound port");
    let client = client(identity("Laptop", "CLIENT-1"), address);
    established(&host);
    established(&client);
    client.with(|c, now| c.close(now, ByeReason::UserTerminated));
    next_event(&host, |e| matches!(e, Event::Closed { .. }).then_some(()));
    assert_eq!(host.local_addr().unwrap(), address);
    let taken = std::net::UdpSocket::bind(address).unwrap_err();
    assert_eq!(taken.kind(), std::io::ErrorKind::AddrInUse);
}

/// A Host sends from the port it listens on: the datagram a peer receives
/// comes from the Host's own address.
/// Spec: m2-124/3.2#2
#[test]
fn a_host_sends_from_the_port_it_listens_on() {
    let host = host(host_config(identity("Studio", "HOST-1")));
    let peer = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(HANG_GUARD)).unwrap();
    let mut invitation = DatagramBuilder::new();
    invitation.push(&Command::Invitation(Invitation {
        methods: AuthMethods::empty(),
        identity: identity("Laptop", "CLIENT-1"),
    }));
    peer.send_to(&invitation.finish(), host.local_addr().unwrap())
        .unwrap();
    let mut reply = [0u8; 2048];
    let (len, source) = peer.recv_from(&mut reply).unwrap();
    assert_eq!(source, host.local_addr().unwrap());
    let commands: Vec<_> = Commands::new(&reply[..len])
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(matches!(&commands[..], [Command::Accepted(_)]));
}

/// A Client's port is its own for the Session: a second Client of the same
/// Host runs from a different port, and the first port cannot be bound again
/// while its link lives.
/// Spec: m2-124/2.2#2, m2-124/2.2#3, m2-124/3.3#6
#[test]
fn a_second_session_to_one_host_runs_from_a_different_client_port() {
    let host = host(host_config(identity("Studio", "HOST-1")));
    let first = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    let second = client(identity("Tablet", "CLIENT-2"), host.local_addr().unwrap());
    established(&first);
    established(&second);
    assert_ne!(first.local_addr().unwrap(), second.local_addr().unwrap());
    assert_eq!(host.with(|h, _| h.session_count()), 2);
    let taken = std::net::UdpSocket::bind(first.local_addr().unwrap()).unwrap_err();
    assert_eq!(taken.kind(), std::io::ErrorKind::AddrInUse);
}

/// A [`NetworkEndpoint`] whose `on_message` panics: its socket task ends.
#[derive(Debug)]
struct Panics;

impl NetworkEndpoint for Panics {
    fn on_message(&mut self, _: std::net::SocketAddr, _: &[u8], _: Instant) {
        panic!("the endpoint refuses every datagram");
    }
    fn on_timeout(&mut self, _: Instant) {}
    fn poll_transmit(&mut self) -> Option<tutti_midi_network::Transmit> {
        None
    }
    fn poll_event(&mut self) -> Option<Event> {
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
/// again, with the cause in `failure`.
#[test]
fn a_stream_whose_task_ended_yields_none_and_keeps_yielding_none() {
    let link = linked(Panics);
    assert!(link.failure().is_none(), "the task is running");
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .send_to(b"x", link.local_addr().unwrap())
        .unwrap();
    let mut events = link.events();
    assert_eq!(block_on_within(events.next(), HANG_GUARD), Some(None));
    assert_eq!(block_on_within(events.next(), HANG_GUARD), Some(None));
    assert!(link.failure().is_some());
}

/// `pending` takes what is queued and returns without waiting: an idle link
/// has nothing, and what a Session queued is taken once.
#[test]
fn pending_takes_only_what_is_queued_and_does_not_wait() {
    let host = host(host_config(identity("Studio", "HOST-1")));
    assert_eq!(host.pending().count(), 0, "nothing queued, nothing awaited");
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    // Wait for the Host's Established, which leaves nothing else queued ahead
    // of the UMP that follows.
    established(&host);
    established(&client);
    client.with(|c, now| c.send(now, &[note_on(60)])).unwrap();
    let mut got = Vec::new();
    let hang_guard = Instant::now() + HANG_GUARD;
    while got.is_empty() {
        assert!(Instant::now() < hang_guard, "the UMP never arrived");
        got.extend(host.pending());
        std::thread::yield_now();
    }
    assert!(matches!(&got[..], [Event::Ump { packet, .. }] if *packet == note_on(60)));
    assert_eq!(host.pending().count(), 0, "a taken event is not read again");
}

/// A [`NetworkEndpoint`] that yields `owed` events, one per `poll_event`, and reports `lost` as
/// its losses.
#[derive(Debug, Default)]
struct Flood {
    owed: usize,
    lost: u64,
}

impl NetworkEndpoint for Flood {
    fn on_message(&mut self, _: std::net::SocketAddr, _: &[u8], _: Instant) {}
    fn on_timeout(&mut self, _: Instant) {}
    fn poll_transmit(&mut self) -> Option<tutti_midi_network::Transmit> {
        None
    }
    fn poll_event(&mut self) -> Option<Event> {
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
/// given at its construction).
#[test]
fn the_link_adds_no_cap_and_no_losses_to_the_endpoints() {
    let link = linked(Flood::default());
    let events = 2 * MAX_QUEUED_EVENTS.get().get();
    link.with(|flood, _| {
        flood.owed = events;
        flood.lost = 7;
    });
    assert_eq!(link.pending().count(), events);
    assert_eq!(link.dropped(), Losses::lost(7));
}

/// Dropping a Client's link sends its Bye: the Host sees the Session end
/// from the remote side.
/// Spec: m2-124/6.16#1
#[test]
fn dropping_a_client_link_ends_its_session_at_the_host() {
    let host = host(host_config(identity("Studio", "HOST-1")));
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    established(&host);
    established(&client);
    drop(client);
    let (ended_by, reason) = next_event(&host, |e| match e {
        Event::Closed {
            ended_by, reason, ..
        } => Some((*ended_by, *reason)),
        _ => None,
    });
    assert_eq!(
        (ended_by, reason),
        (EndedBy::Remote, Field::from(ByeReason::PowerDown))
    );
}

/// Dropping a Host's link sends a Bye to each Client it serves.
/// Spec: m2-124/6.16#1
#[test]
fn dropping_a_host_link_ends_every_session_at_its_clients() {
    let host = host(host_config(identity("Studio", "HOST-1")));
    let clients = ["CLIENT-1", "CLIENT-2"]
        .map(|id| client(identity("Laptop", id), host.local_addr().unwrap()));
    for c in &clients {
        established(c);
    }
    drop(host);
    for c in &clients {
        let closed = next_event(c, |e| match e {
            Event::Closed {
                ended_by, reason, ..
            } => Some((*ended_by, *reason)),
            _ => None,
        });
        assert_eq!(closed, (EndedBy::Remote, Field::from(ByeReason::PowerDown)));
    }
}

/// A [`NetworkEndpoint`] that reports each datagram it is given as a `Reset`
/// from the sender, and wants the clock at once when told to.
#[derive(Debug, Default)]
struct Echo {
    due: Option<Instant>,
    heard: VecDeque<Event>,
}

impl NetworkEndpoint for Echo {
    fn on_message(&mut self, from: std::net::SocketAddr, _: &[u8], _: Instant) {
        self.heard.push_back(Event::Reset { peer: from });
    }
    fn on_timeout(&mut self, _: Instant) {
        self.due = None;
    }
    fn poll_transmit(&mut self) -> Option<tutti_midi_network::Transmit> {
        None
    }
    fn poll_event(&mut self) -> Option<Event> {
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
    let link = linked(Echo::default());
    let to = link.local_addr().unwrap();
    let other = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let other_addr = other.local_addr().unwrap();
    let from_other = |event: &Event| match event {
        Event::Reset { peer } => Some(*peer),
        _ => None,
    };

    other.send_to(&[], to).unwrap();
    assert_eq!(next_event(&link, from_other), other_addr);

    // The poke goes out inside `with`, before the next datagram is sent, and
    // loopback keeps their order: were the poke fed to the endpoint, its
    // event would come first.
    link.with(|echo, now| echo.due = Some(now));
    other.send_to(b"x", to).unwrap();
    assert_eq!(next_event(&link, from_other), other_addr);
}

/// A [`NetworkEndpoint`] that reports a `Reset` when its deadline passes.
#[derive(Debug, Default)]
struct Alarm {
    due: Option<Instant>,
    rang: VecDeque<Event>,
}

impl NetworkEndpoint for Alarm {
    fn on_message(&mut self, _: std::net::SocketAddr, _: &[u8], _: Instant) {}
    fn on_timeout(&mut self, now: Instant) {
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
            self.rang.push_back(Event::Reset {
                peer: "127.0.0.1:9".parse().unwrap(),
            });
        }
    }
    fn poll_transmit(&mut self) -> Option<tutti_midi_network::Transmit> {
        None
    }
    fn poll_event(&mut self) -> Option<Event> {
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
    let link = linked(Alarm::default());
    link.with(|alarm, now| alarm.due = Some(now + Duration::from_millis(30)));
    let peer = next_event(&link, |e| match e {
        Event::Reset { peer } => Some(*peer),
        _ => None,
    });
    assert_eq!(peer, "127.0.0.1:9".parse().unwrap());
}

/// Closing a link says Bye to its peer and ends its Session: the peer sees the Bye
/// from the closing end, and a send after the close finds no Session established.
/// Closing again changes nothing.
/// Spec: m2-124/6.16#1
#[test]
fn close_says_bye_and_a_send_after_it_fails() {
    let host = host(host_config(identity("Studio", "HOST-1")));
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    established(&host);
    established(&client);

    client.close();
    let (ended_by, reason) = next_event(&host, |e| match e {
        Event::Closed {
            ended_by, reason, ..
        } => Some((*ended_by, *reason)),
        _ => None,
    });
    assert_eq!(
        (ended_by, reason),
        (EndedBy::Remote, Field::from(ByeReason::PowerDown))
    );
    assert!(
        client.with(|c, now| c.send(now, &[note_on(60)])).is_err(),
        "no Session is established after a close"
    );
    client.close();
}

/// Dropping the link ends `run`: the loop returns, and its handle joins.
#[test]
fn the_loop_returns_once_its_link_is_dropped() {
    let (link, socket_loop) = NetworkLink::bind("127.0.0.1:0", Echo::default()).unwrap();
    let runner = run_on_thread(socket_loop);
    drop(link);
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || done_tx.send(runner.join()).unwrap());
    assert!(
        done_rx
            .recv_timeout(HANG_GUARD)
            .expect("run returns within the hang guard")
            .is_ok(),
        "the loop does not panic"
    );
}

/// A loop dropped without running ends the link's stream with a cause.
#[test]
fn a_loop_dropped_unrun_ends_the_stream() {
    let (link, socket_loop) = NetworkLink::bind("127.0.0.1:0", Echo::default()).unwrap();
    assert!(link.failure().is_none());
    drop(socket_loop);
    let mut events = link.events();
    assert_eq!(block_on_within(events.next(), HANG_GUARD), Some(None));
    assert!(link.failure().is_some());
}

/// A [`NetworkEndpoint`] that queues numbered datagrams for one peer, the number counted under
/// the link's lock.
#[derive(Debug)]
struct Numbered {
    to: std::net::SocketAddr,
    next: u32,
    queued: VecDeque<tutti_midi_network::Transmit>,
}

impl Numbered {
    fn queue(&mut self, count: u32) {
        for _ in 0..count {
            self.queued.push_back(tutti_midi_network::Transmit {
                to: self.to,
                datagram: self.next.to_be_bytes().to_vec(),
            });
            self.next += 1;
        }
    }
}

impl NetworkEndpoint for Numbered {
    fn on_message(&mut self, _: std::net::SocketAddr, _: &[u8], _: Instant) {}
    fn on_timeout(&mut self, _: Instant) {}
    fn poll_transmit(&mut self) -> Option<tutti_midi_network::Transmit> {
        self.queued.pop_front()
    }
    fn poll_event(&mut self) -> Option<Event> {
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
    let link = std::sync::Arc::new(linked(endpoint));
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
    assert_eq!(link.dropped_sends(), Losses::ZERO);
}
