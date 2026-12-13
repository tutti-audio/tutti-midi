//! Links over real UDP sockets on the loopback interface.

use std::time::Duration;

use tutti_ump::Instant;
use tutti_ump::reserved::MaybeReserved;
use web_time::Instant as OsInstant;

use tutti_network_midi::{
    Admission, ByeReason, Client, Credentials, EndedBy, EndpointIdentity, Event, Host, HostConfig,
    SessionState,
};
use tutti_network_midi_udp::{LinkLoop, NetworkLink, OsNonceSource, Role};

use crate::figures::{LONGEST_WAIT, MAX_QUEUED_EVENTS, SHORTEST_WAIT, host_config, session_config};
use crate::sim::{identity, note_on};

/// A hang guard: a wait that ends in time never reaches it.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// Runs `socket_loop` on a thread of its own, as an application does.
fn run_on_thread<E: Role + Send + 'static>(
    socket_loop: LinkLoop<E>,
) -> std::thread::JoinHandle<std::io::Result<()>> {
    std::thread::spawn(move || socket_loop.run(LONGEST_WAIT, SHORTEST_WAIT))
}

/// The next event of `link` that `want` takes, skipping the others.
fn next_event<E: Role + Send + 'static, T>(
    link: &NetworkLink<E>,
    mut want: impl FnMut(&Event) -> Option<T>,
) -> T {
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

fn established<E: Role + Send + 'static>(peer: &NetworkLink<E>) -> EndpointIdentity {
    next_event(peer, |e| match e {
        Event::Established { remote, .. } => Some(*remote),
        _ => None,
    })
}

fn host(config: HostConfig) -> NetworkLink<Host> {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let (link, socket_loop) = NetworkLink::host(socket, Host::new(config, OsNonceSource));
    run_on_thread(socket_loop);
    link
}

/// A Client link that has invited the Host at `host`.
fn client(identity: EndpointIdentity, host: std::net::SocketAddr) -> NetworkLink<Client> {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let client =
        crate::figures::client(identity, Credentials::none(), host, Instant::from_micros(0));
    let (link, socket_loop) = NetworkLink::connect(socket, client);
    run_on_thread(socket_loop);
    link.with(|c, now| c.connect(now)).unwrap();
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
    host.with(|h, now| h.accept(now, peer)).unwrap();
    assert_eq!(established(&host), identity("Laptop", "CLIENT-1"));
    assert_eq!(established(&client), identity("Studio", "HOST-1"));
    assert_eq!(
        client.with(|c, _| c.state()).unwrap(),
        SessionState::Established
    );

    // Client to host and back.
    let notes = [note_on(60), note_on(64), note_on(67)];
    client.with(|c, now| c.send(now, &notes)).unwrap().unwrap();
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
        .unwrap()
        .unwrap();
    let back = next_event(&client, |e| match e {
        Event::Ump { packet, .. } => Some(*packet),
        _ => None,
    });
    assert_eq!(back, note_on(72));

    client
        .with(|c, now| c.close(now, ByeReason::UserTerminated))
        .unwrap();
    let (ended_by, reason) = next_event(&host, |e| match e {
        Event::Closed {
            ended_by, reason, ..
        } => Some((*ended_by, *reason)),
        _ => None,
    });
    assert_eq!(
        (ended_by, reason),
        (
            EndedBy::Remote,
            MaybeReserved::from(ByeReason::UserTerminated)
        )
    );
    let (ended_by, _) = next_event(&client, |e| match e {
        Event::Closed {
            ended_by, reason, ..
        } => Some((*ended_by, *reason)),
        _ => None,
    });
    assert_eq!(ended_by, EndedBy::Local);
    assert_eq!(client.with(|c, _| c.state()).unwrap(), SessionState::Idle);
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
        device_client.with(|c, _| c.state()).unwrap(),
        SessionState::Established
    );
    assert_eq!(device_host.with(|h, _| h.session_count()).unwrap(), 1);
    assert_eq!(other_host.with(|h, _| h.session_count()).unwrap(), 1);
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
    assert_eq!(clients[0].with(|c, _| c.remote()).unwrap(), Some(keys));
    assert_eq!(clients[1].with(|c, _| c.remote()).unwrap(), Some(synth));
    assert_eq!(hosts[0].with(|h, _| h.session_count()).unwrap(), 1);
    assert_eq!(hosts[1].with(|h, _| h.session_count()).unwrap(), 1);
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
    client
        .with(|c, now| c.close(now, ByeReason::UserTerminated))
        .unwrap();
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
    let now = Instant::from_micros(0);
    let mut laptop = Client::new(
        identity("Laptop", "CLIENT-1"),
        Credentials::none(),
        session_config(),
        host.local_addr().unwrap(),
        MAX_QUEUED_EVENTS,
        now,
    );
    laptop.connect(now);
    let invitation = laptop.next_transmit().unwrap();
    peer.send_to(&invitation.datagram, invitation.to).unwrap();
    let mut reply = [0u8; 2048];
    let (len, source) = peer.recv_from(&mut reply).unwrap();
    assert_eq!(source, host.local_addr().unwrap());
    laptop.on_message(source, &reply[..len], Instant::from_micros(1));
    assert_eq!(laptop.state(), SessionState::Established);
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
    assert_eq!(host.with(|h, _| h.session_count()).unwrap(), 2);
    let taken = std::net::UdpSocket::bind(first.local_addr().unwrap()).unwrap_err();
    assert_eq!(taken.kind(), std::io::ErrorKind::AddrInUse);
}

/// `next_event` takes what is queued and returns without waiting: an idle link has nothing, and
/// what a Session queued is taken once.
#[test]
fn next_event_takes_only_what_is_queued_and_does_not_wait() {
    let host = host(host_config(identity("Studio", "HOST-1")));
    assert!(
        host.next_event().is_none(),
        "nothing queued, nothing awaited"
    );
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    // Wait for the Host's Established, which leaves nothing else queued ahead
    // of the UMP that follows.
    established(&host);
    established(&client);
    client
        .with(|c, now| c.send(now, &[note_on(60)]))
        .unwrap()
        .unwrap();
    let mut got = Vec::new();
    let hang_guard = OsInstant::now() + HANG_GUARD;
    while got.is_empty() {
        assert!(OsInstant::now() < hang_guard, "the UMP never arrived");
        got.extend(host.next_event());
        std::thread::yield_now();
    }
    assert!(matches!(&got[..], [Event::Ump { packet, .. }] if *packet == note_on(60)));
    assert!(
        host.next_event().is_none(),
        "a taken event is not read again"
    );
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
        (EndedBy::Remote, MaybeReserved::from(ByeReason::PowerDown))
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
        assert_eq!(
            closed,
            (EndedBy::Remote, MaybeReserved::from(ByeReason::PowerDown))
        );
    }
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
        (EndedBy::Remote, MaybeReserved::from(ByeReason::PowerDown))
    );
    assert!(
        client
            .with(|c, now| c.send(now, &[note_on(60)]))
            .unwrap()
            .is_err(),
        "no Session is established after a close"
    );
    client.close();
}

/// Dropping the link ends `run`: the loop returns `Ok`, and its handle joins.
#[test]
fn the_loop_returns_ok_once_its_link_is_dropped() {
    let (link, socket_loop) = NetworkLink::host(
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
        Host::new(host_config(identity("Studio", "HOST-1")), OsNonceSource),
    );
    let runner = run_on_thread(socket_loop);
    drop(link);
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || done_tx.send(runner.join()).unwrap());
    let returned = done_rx
        .recv_timeout(HANG_GUARD)
        .expect("run returns within the hang guard")
        .expect("the loop does not panic");
    assert!(returned.is_ok());
}

/// Closing a Host's link sends a Bye to every Session it holds, a pending Invitation included:
/// the Client of an accepted Session and the Client still waiting for the Host's answer both
/// see the Host end it with Power Down.
/// Spec: m2-124/6.16#1
#[test]
fn close_sends_a_bye_to_every_session_of_a_host_a_pending_one_included() {
    let mut config = host_config(identity("Studio", "HOST-1"));
    config = config.admission(Admission::Confirm);
    let host = host(config);
    let accepted = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    let peer = next_event(&host, |e| match e {
        Event::Confirm { peer, .. } => Some(*peer),
        _ => None,
    });
    assert_eq!(peer, accepted.local_addr().unwrap());
    host.with(|h, now| h.accept(now, peer)).unwrap();
    established(&accepted);
    let pending = client(identity("Tablet", "CLIENT-2"), host.local_addr().unwrap());
    next_event(&host, |e| matches!(e, Event::Confirm { .. }).then_some(()));
    assert_eq!(host.with(|h, _| h.sessions().count()).unwrap(), 2);

    host.close();
    for c in [&accepted, &pending] {
        let closed = next_event(c, |e| match e {
            Event::Closed {
                ended_by, reason, ..
            } => Some((*ended_by, *reason)),
            _ => None,
        });
        assert_eq!(
            closed,
            (EndedBy::Remote, MaybeReserved::from(ByeReason::PowerDown))
        );
    }
}
