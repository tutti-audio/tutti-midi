//! Links over real UDP sockets on the loopback interface.

use std::time::Duration;

use tutti_ump::Instant;
use tutti_ump::reserved::MaybeReserved;
use tutti_units::Losses;
use web_time::Instant as OsInstant;

use std::net::SocketAddr;
use std::num::{NonZeroU16, NonZeroUsize};

use tutti_network_midi::{Client, EndpointIdentity, Event, Host, SessionConfig, bye, session};

use tutti_network_midi::authentication::Credentials;

use tutti_network_midi::config::{
    EventCapacity, IdleIntervalLimit, PendingTimeout, PingInterval, PingTimeout, RepeatTimeout,
};

use std::ops::Deref;
use std::sync::mpsc::{Receiver, channel};
use tutti_network_midi::session::EndedBy;
use tutti_network_midi_udp::{Builder, NetworkLink, Role};

use crate::figures::builder;
use crate::sim::{identity, note_on};

/// A hang guard: a wait that ends in time never reaches it.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// A link and the channel its `notify` hook signals: a test waits on the hook and never sleeps.
struct Wired<E: Role + Send + 'static> {
    link: NetworkLink<E>,
    woken: Receiver<()>,
}

impl<E: Role + Send + 'static> Deref for Wired<E> {
    type Target = NetworkLink<E>;
    fn deref(&self) -> &NetworkLink<E> {
        &self.link
    }
}

/// `builder` with a hook that signals the returned channel.
fn wire(builder: Builder) -> (Builder, Receiver<()>) {
    let (wake, woken) = channel();
    let builder = builder.notify(move || {
        let _ = wake.send(());
    });
    (builder, woken)
}

/// The next event of `link` that `want` takes, skipping the others: it reads what is queued, then
/// waits for the hook.
fn next_event<E: Role + Send + 'static, T>(
    link: &Wired<E>,
    mut want: impl FnMut(&Event) -> Option<T>,
) -> T {
    loop {
        while let Some(arrival) = link.next_event() {
            if let Some(found) = want(&arrival.event) {
                return found;
            }
        }
        link.woken
            .recv_timeout(HANG_GUARD)
            .expect("no event within the hang guard");
    }
}

fn established<E: Role + Send + 'static>(peer: &Wired<E>) -> EndpointIdentity {
    next_event(peer, |e| match e {
        Event::Established { remote, .. } => Some(*remote),
        _ => None,
    })
}

/// The address a Host sees a link's UDP packets come from: its port, on the loopback address the
/// link's unspecified one routes through.
fn seen_as<E: Role + Send + 'static>(link: &NetworkLink<E>) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], link.local_addr().unwrap().port()))
}

/// A Host link on loopback that runs `builder`'s figures.
fn host_with(builder: Builder, identity: EndpointIdentity) -> Wired<Host> {
    let (builder, woken) = wire(builder);
    let link = builder.host("127.0.0.1:0", identity).unwrap();
    Wired { link, woken }
}

/// A Host link on loopback that accepts every Invitation.
fn host(identity: EndpointIdentity) -> Wired<Host> {
    host_with(builder().admit_all(), identity)
}

/// A Client link that has invited the Host at `host`.
fn client(identity: EndpointIdentity, host: SocketAddr) -> Wired<Client> {
    let (builder, woken) = wire(builder());
    let link = builder.connect(host, identity).unwrap();
    Wired { link, woken }
}

/// The session figures of an endpoint a test drives by hand, without a link.
///
/// # Panics
///
/// Never: every figure is within its type's range.
#[must_use]
pub(crate) fn session_config() -> SessionConfig {
    SessionConfig::new(
        PingInterval::new(Duration::from_millis(2_000)).expect("within 1 ms to 1 h"),
        PingTimeout::new(Duration::from_millis(6_000)).expect("within 1 ms to 1 h"),
        RepeatTimeout::new(Duration::from_millis(5_000)).expect("within 1 ms to 1 h"),
        PendingTimeout::new(Duration::from_millis(60_000)).expect("within 1 ms to 1 h"),
        IdleIntervalLimit::new(Duration::from_millis(2_000)).expect("within 1 ms to 1 h"),
        NonZeroU16::new(256).unwrap(),
        NonZeroUsize::new(8).unwrap(),
    )
}

/// An invitation to a confirming Host reaches the application as an Invitation
/// event, the application's accept establishes the Session at both ends, UMP
/// arrives once and in order each way, and a Bye ends it at both.
/// Spec: m2-124/6.4#1, m2-124/6.5#1, m2-124/6.16#1, m2-124/2.2#1, m2-124/3.3#1
#[test]
fn a_session_runs_over_two_links_from_invitation_to_bye() {
    let host = host_with(builder(), identity("Studio", "HOST-1"));
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    let client_addr = seen_as(&client);

    let (peer, remote) = next_event(&host, |e| match e {
        Event::Invitation { peer, remote } => Some((*peer, *remote)),
        _ => None,
    });
    assert_eq!(peer, client_addr);
    assert_eq!(remote, identity("Laptop", "CLIENT-1"));
    host.accept(peer).unwrap();
    assert_eq!(established(&host), identity("Laptop", "CLIENT-1"));
    assert_eq!(established(&client), identity("Studio", "HOST-1"));
    assert_eq!(client.state(), session::State::EstablishedSession);

    // Client to host and back.
    let notes = [note_on(60), note_on(64), note_on(67)];
    client.send(&notes).unwrap();
    let heard: Vec<_> = (0..notes.len())
        .map(|_| {
            next_event(&host, |e| match e {
                Event::Ump { packet, .. } => Some(*packet),
                _ => None,
            })
        })
        .collect();
    assert_eq!(heard, notes, "UMPs arrive once and in order");
    host.send(client_addr, &[note_on(72)]).unwrap();
    let back = next_event(&client, |e| match e {
        Event::Ump { packet, .. } => Some(*packet),
        _ => None,
    });
    assert_eq!(back, note_on(72));

    client.close_session().unwrap();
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
            MaybeReserved::from(bye::Reason::UserTerminatedSession)
        )
    );
    let (ended_by, _) = next_event(&client, |e| match e {
        Event::Closed {
            ended_by, reason, ..
        } => Some((*ended_by, *reason)),
        _ => None,
    });
    assert_eq!(ended_by, EndedBy::Local);
    assert_eq!(client.state(), session::State::Idle);
}

/// A Client holding the secret a Host demands is admitted without the application's answer.
/// Spec: m2-124/6.9#1
#[test]
fn a_client_with_the_shared_secret_authenticates_against_a_host_that_demands_it() {
    let host = host_with(
        builder().shared_secret("1234"),
        identity("Studio", "HOST-1"),
    );
    let (builder, woken) = wire(builder().secret("1234"));
    let link = Wired {
        link: builder
            .connect(host.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
            .unwrap(),
        woken,
    };
    assert_eq!(established(&host), identity("Laptop", "CLIENT-1"));
    assert_eq!(established(&link), identity("Studio", "HOST-1"));
}

/// Spec: m2-124/6.10#1
#[test]
fn a_client_with_a_user_authenticates_against_a_host_that_lists_it() {
    let host = host_with(
        builder().users([("grace", "hopper"), ("ada", "lovelace")]),
        identity("Studio", "HOST-1"),
    );
    let (builder, woken) = wire(builder().user("ada", "lovelace"));
    let link = Wired {
        link: builder
            .connect(host.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
            .unwrap(),
        woken,
    };
    assert_eq!(established(&host), identity("Laptop", "CLIENT-1"));
    assert_eq!(established(&link), identity("Studio", "HOST-1"));
}

/// `admit_all` admits an Invitation with no `accept`: the Session is established at both ends
/// though the application never answers an Invitation event.
/// Spec: m2-124/6.4#1
#[test]
fn admit_all_establishes_a_session_with_no_answer_from_the_application() {
    let host = host_with(builder().admit_all(), identity("Studio", "HOST-1"));
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    assert_eq!(established(&client), identity("Studio", "HOST-1"));
    assert_eq!(host.session_count(), 1);
}

/// A device that serves a Client and is a Client of another Host at once,
/// each role on its own socket and both under one identity.
/// Spec: m2-124/9#1
#[test]
fn a_device_serves_a_client_and_is_a_client_of_another_host_on_two_ports() {
    let device = identity("Workbench", "DEV-1");
    let other_host = host(identity("Studio", "HOST-1"));
    let device_host = host(device);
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
    assert_eq!(device_client.state(), session::State::EstablishedSession);
    assert_eq!(device_host.session_count(), 1);
    assert_eq!(other_host.session_count(), 1);
}

/// A device with two UMP Endpoints runs a Host for each, each with its own
/// port and name and the Product Instance Id they share.
/// Spec: m2-124/10#1, m2-124/3.2#5, m2-124/4.4#7, m2-124/10#2
#[test]
fn a_device_with_two_endpoints_runs_a_host_for_each_on_its_own_port_and_name() {
    let (keys, synth) = (identity("Keys", "DEV-1"), identity("Synth", "DEV-1"));
    let hosts = [keys, synth].map(host);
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
    assert_eq!(clients[0].remote(), Some(keys));
    assert_eq!(clients[1].remote(), Some(synth));
    assert_eq!(hosts[0].session_count(), 1);
    assert_eq!(hosts[1].session_count(), 1);
}

/// A Host holds the one port it bound for as long as it lives: the address is
/// the same before and after a Session, and no other socket can take it.
/// Spec: m2-124/3.2#1
#[test]
fn a_host_holds_the_one_port_it_bound_for_its_whole_life() {
    let host = host(identity("Studio", "HOST-1"));
    let address = host.local_addr().unwrap();
    assert_ne!(address.port(), 0, "a dedicated, bound port");
    let client = client(identity("Laptop", "CLIENT-1"), address);
    established(&host);
    established(&client);
    client.close_session().unwrap();
    next_event(&host, |e| matches!(e, Event::Closed { .. }).then_some(()));
    assert_eq!(host.local_addr().unwrap(), address);
    let taken = std::net::UdpSocket::bind(address).unwrap_err();
    assert_eq!(taken.kind(), std::io::ErrorKind::AddrInUse);
}

/// A Host sends from the port it listens on: the UDP packet a peer receives
/// comes from the Host's own address.
/// Spec: m2-124/3.2#2
#[test]
fn a_host_sends_from_the_port_it_listens_on() {
    // The peer is a bare socket that never answers the Bye of the Host's close, which waits
    // for the repeat timeout.
    let host = host_with(
        builder()
            .admit_all()
            .repeat_timeout(Duration::from_millis(100)),
        identity("Studio", "HOST-1"),
    );
    let peer = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(HANG_GUARD)).unwrap();
    let now = Instant::from_micros(0);
    let mut laptop = Client::new(
        identity("Laptop", "CLIENT-1"),
        Credentials::default(),
        session_config(),
        host.local_addr().unwrap(),
        EventCapacity::new(4096).unwrap(),
        now,
    );
    laptop.connect(now);
    let invitation = laptop.next_transmit().unwrap();
    peer.send_to(&invitation.udp_packet, invitation.to).unwrap();
    let mut reply = [0u8; 2048];
    let (len, source) = peer.recv_from(&mut reply).unwrap();
    assert_eq!(source, host.local_addr().unwrap());
    laptop.on_udp_packet(source, &reply[..len], Instant::from_micros(1));
    assert_eq!(laptop.state(), session::State::EstablishedSession);
}

/// A Client's port is its own for the Session: a second Client of the same
/// Host runs from a different port, and the first port cannot be bound again
/// while its link lives.
/// Spec: m2-124/2.2#2, m2-124/2.2#3, m2-124/3.3#6
#[test]
fn a_second_session_to_one_host_runs_from_a_different_client_port() {
    let host = host(identity("Studio", "HOST-1"));
    let first = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    let second = client(identity("Tablet", "CLIENT-2"), host.local_addr().unwrap());
    established(&first);
    established(&second);
    assert_ne!(first.local_addr().unwrap(), second.local_addr().unwrap());
    assert_eq!(host.session_count(), 2);
    let taken = std::net::UdpSocket::bind(first.local_addr().unwrap()).unwrap_err();
    assert_eq!(taken.kind(), std::io::ErrorKind::AddrInUse);
}

/// `next_event` takes what is queued and returns without waiting: an idle link has nothing, and
/// what a Session queued is taken once.
#[test]
fn next_event_takes_only_what_is_queued_and_does_not_wait() {
    let host = host(identity("Studio", "HOST-1"));
    assert!(
        host.next_event().is_none(),
        "nothing queued, nothing awaited"
    );
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    // Wait for the Host's Established, which leaves nothing else queued ahead
    // of the UMP that follows.
    established(&host);
    established(&client);
    client.send(&[note_on(60)]).unwrap();
    let mut got = Vec::new();
    let hang_guard = OsInstant::now() + HANG_GUARD;
    while got.is_empty() {
        assert!(OsInstant::now() < hang_guard, "the UMP never arrived");
        got.extend(host.next_event().map(|arrival| arrival.event));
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
    let host = host(identity("Studio", "HOST-1"));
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
        (EndedBy::Remote, MaybeReserved::from(bye::Reason::PowerDown))
    );
}

/// Dropping a Host's link sends a Bye to each Client it serves.
/// Spec: m2-124/6.16#1
#[test]
fn dropping_a_host_link_ends_every_session_at_its_clients() {
    let host = host(identity("Studio", "HOST-1"));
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
            (EndedBy::Remote, MaybeReserved::from(bye::Reason::PowerDown))
        );
    }
}

/// Closing a link says Bye to its peer and ends its Session: the peer sees the Bye
/// from the closing end, and a send after the close is refused as `Closed`.
/// Closing again changes nothing.
/// Spec: m2-124/6.16#1
#[test]
fn close_says_bye_and_a_send_after_it_fails() {
    let host = host(identity("Studio", "HOST-1"));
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
        (EndedBy::Remote, MaybeReserved::from(bye::Reason::PowerDown))
    );
    assert!(
        matches!(
            client.send(&[note_on(60)]),
            Err(tutti_network_midi_udp::Error::Closed)
        ),
        "a send on a closed link is refused as closed"
    );
    client.close();
}

/// Dropping the link stops its thread and joins it: `drop` returns, though the thread was in a
/// read.
#[test]
fn dropping_the_link_stops_and_joins_its_thread() {
    let link = builder()
        .admit_all()
        .host("127.0.0.1:0", identity("Studio", "HOST-1"))
        .unwrap();
    joined(std::thread::spawn(move || drop(link)));
}

/// Dropping a link whose peer never answers returns without waiting for a Bye Reply, and the
/// peer saw one Bye. The test asserts completion within the hang guard, never a duration: the
/// repeat timeout is the default 5 s, which a drop that waited would have to pass.
/// Spec: m2-124/6.16#1
#[test]
fn dropping_a_link_whose_peer_never_answers_returns_after_one_bye() {
    let peer = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(HANG_GUARD)).unwrap();
    // A repeat timeout far past the hang guard: a drop that waited for the Bye Reply would
    // still be waiting when the guard fails the test.
    let link = builder()
        .repeat_timeout(Duration::from_secs(3600))
        .connect(peer.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
        .unwrap();
    joined(std::thread::spawn(move || drop(link)));
    // The drop has returned, so its Bye is already in the peer's queue. Table 26: a Bye is
    // command code 0xF0 right after the 4-byte signature.
    let mut buffer = [0u8; 2048];
    loop {
        let (len, _) = peer.recv_from(&mut buffer).expect("a Bye reaches the peer");
        assert!(len >= 8 && &buffer[..4] == b"MIDI");
        if buffer[4] == 0xF0 {
            break;
        }
    }
}

/// Joins `runner` within the hang guard.
fn joined<T: Send + 'static>(runner: std::thread::JoinHandle<T>) -> T {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(runner.join()).unwrap());
    finished
        .recv_timeout(HANG_GUARD)
        .expect("the thread returns within the hang guard")
        .expect("the thread does not panic")
}

/// Closing a Host's link sends a Bye to every Session it holds, a pending Invitation included:
/// the Client of an accepted Session and the Client still waiting for the Host's answer both
/// see the Host end it with Power Down.
/// Spec: m2-124/6.16#1
#[test]
fn close_sends_a_bye_to_every_session_of_a_host_a_pending_one_included() {
    let host = host_with(builder(), identity("Studio", "HOST-1"));
    let accepted = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    let peer = next_event(&host, |e| match e {
        Event::Invitation { peer, .. } => Some(*peer),
        _ => None,
    });
    assert_eq!(peer, seen_as(&accepted));
    host.accept(peer).unwrap();
    established(&accepted);
    let pending = client(identity("Tablet", "CLIENT-2"), host.local_addr().unwrap());
    next_event(&host, |e| {
        matches!(e, Event::Invitation { .. }).then_some(())
    });
    assert_eq!(host.sessions().len(), 2);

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
            (EndedBy::Remote, MaybeReserved::from(bye::Reason::PowerDown))
        );
    }
}

/// The Bye of a closing Client is repeated until a Bye Reply arrives (M2-124 section 6.16), and
/// `close` returns only afterwards. A peer that answers nothing sees the Bye again and again; its
/// Bye Reply ends the repeats and the close.
/// Spec: m2-124/6.16#1
#[test]
fn a_bye_is_repeated_until_its_bye_reply_arrives_and_then_close_returns() {
    let peer = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(HANG_GUARD)).unwrap();
    let link = builder()
        .repeat_delay(Duration::from_millis(10))
        .connect(peer.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
        .unwrap();
    // `close` waits for the Bye Reply, so it runs on a thread of the test.
    let closer = std::thread::spawn(move || link.close());

    // The Invitation's repeats come as well; count only Byes (M2-124 Table 26: command code 0xF0
    // right after the 4-byte signature).
    let mut buffer = [0u8; 2048];
    let mut byes = 0;
    let mut from_client = None;
    while byes < 3 {
        let (len, from) = peer.recv_from(&mut buffer).unwrap();
        assert!(len >= 8 && &buffer[..4] == b"MIDI");
        if buffer[4] == 0xF0 {
            byes += 1;
            from_client = Some(from);
        }
    }
    assert!(
        !closer.is_finished(),
        "the Bye is unanswered, so close waits"
    );

    // Table 28: a Bye Reply is command code 0xF1 with no payload.
    peer.send_to(b"MIDI\xF1\x00\x00\x00", from_client.unwrap())
        .unwrap();
    joined(closer);
}

/// A Bye nobody answers is repeated until the repeat timeout, and then `close` returns.
/// Spec: m2-124/6.16#1, m2-124/6.2#2
#[test]
fn an_unanswered_bye_ends_the_close_when_the_repeat_timeout_passes() {
    let peer = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let link = builder()
        .repeat_delay(Duration::from_millis(10))
        .repeat_timeout(Duration::from_millis(100))
        .connect(peer.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
        .unwrap();
    link.close();
    assert!(link.is_closed());
    let mut byes = 0;
    peer.set_nonblocking(true).unwrap();
    let mut buffer = [0u8; 2048];
    while let Ok(len) = peer.recv(&mut buffer) {
        if len >= 8 && buffer[4] == 0xF0 {
            byes += 1;
        }
    }
    assert!(byes >= 2, "the Bye was sent again, not once: {byes}");
}

/// A Host that closes a session ends it with "User terminated session" and holds no Session with
/// that Client afterwards; the Client sees the Bye from the remote end.
/// Spec: m2-124/6.16#1
#[test]
fn a_host_closes_one_session_and_sends_to_a_client_that_is_established() {
    let host = host(identity("Studio", "HOST-1"));
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    established(&host);
    established(&client);
    let peer = seen_as(&client);
    host.send(peer, &[note_on(60)]).unwrap();
    assert_eq!(
        next_event(&client, |e| match e {
            Event::Ump { packet, .. } => Some(*packet),
            _ => None,
        }),
        note_on(60)
    );

    host.close_session(peer).unwrap();
    let closed = next_event(&client, |e| match e {
        Event::Closed {
            ended_by, reason, ..
        } => Some((*ended_by, *reason)),
        _ => None,
    });
    assert_eq!(
        closed,
        (
            EndedBy::Remote,
            MaybeReserved::from(bye::Reason::UserTerminatedSession)
        )
    );
    next_event(&host, |e| matches!(e, Event::Closed { .. }).then_some(()));
    assert!(matches!(
        host.send(peer, &[note_on(60)]),
        Err(tutti_network_midi_udp::Error::Endpoint(_))
    ));
}

/// The default Host leaves every admission to the application: an Invitation is reported as an
/// Invitation event, the Client waits, and `accept` opens the Session.
/// Spec: m2-124/6.4#1
#[test]
fn a_default_host_admits_a_client_only_when_the_application_accepts() {
    let host = host_with(Builder::new(), identity("Studio", "HOST-1"));
    let (builder, woken) = wire(Builder::new());
    let client = Wired {
        link: builder
            .connect(host.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
            .unwrap(),
        woken,
    };

    let peer = next_event(&host, |e| match e {
        Event::Invitation { peer, .. } => Some(*peer),
        _ => None,
    });
    assert_eq!(peer, seen_as(&client));
    assert_eq!(host.state(peer), session::State::PendingInvitation);
    assert_eq!(client.state(), session::State::PendingInvitation);
    host.accept(peer).unwrap();
    established(&client);
    established(&host);
}

/// `reject` refuses the Invitation: the Client is told "user did not accept session".
/// Spec: m2-124/6.16#1
#[test]
fn a_host_that_declines_an_invitation_tells_the_client_the_user_did_not_accept() {
    let host = host_with(Builder::new(), identity("Studio", "HOST-1"));
    let (builder, woken) = wire(Builder::new());
    let client = Wired {
        link: builder
            .connect(host.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
            .unwrap(),
        woken,
    };
    let peer = next_event(&host, |e| match e {
        Event::Invitation { peer, .. } => Some(*peer),
        _ => None,
    });
    host.reject(peer).unwrap();
    let closed = next_event(&client, |e| match e {
        Event::Closed {
            ended_by, reason, ..
        } => Some((*ended_by, *reason)),
        _ => None,
    });
    assert_eq!(
        closed,
        (
            EndedBy::Remote,
            MaybeReserved::from(bye::Reason::UserDidNotAccept)
        )
    );
}

/// A builder's `max_sessions` reaches the Host: with one Session allowed, the second Client is
/// turned away with Bye "Too many opened sessions" (M2-124 section 8, Table 27).
/// Spec: m2-124/8#4
#[test]
fn a_max_sessions_override_turns_the_second_client_away() {
    let host = host_with(
        builder().admit_all().max_sessions(1),
        identity("Studio", "HOST-1"),
    );
    let address = host.local_addr().unwrap();
    let first = client(identity("Laptop", "CLIENT-1"), address);
    established(&first);
    let second = client(identity("Tablet", "CLIENT-2"), address);
    let reason = next_event(&second, |e| match e {
        Event::Closed { reason, .. } => Some(*reason),
        _ => None,
    });
    assert_eq!(
        reason,
        MaybeReserved::from(bye::Reason::TooManyOpenedSessions)
    );
    assert_eq!(host.session_count(), 1);
}

/// The peer of the next `SessionReset` of `link`.
fn session_reset_peer<E: Role + Send + 'static>(link: &Wired<E>) -> SocketAddr {
    next_event(link, |e| match e {
        Event::SessionReset { peer } => Some(*peer),
        _ => None,
    })
}

/// A Client's `session_reset` completes at both ends as a `SessionReset` event, and the Session is
/// Established again with UMP flowing.
/// Spec: m2-124/6.11#1
#[test]
fn a_clients_session_reset_completes_at_both_ends_and_the_session_carries_on() {
    let host = host(identity("Studio", "HOST-1"));
    let host_addr = host.local_addr().unwrap();
    let client = client(identity("Laptop", "CLIENT-1"), host_addr);
    established(&host);
    established(&client);

    client.session_reset().unwrap();
    assert_eq!(session_reset_peer(&host), seen_as(&client));
    assert_eq!(
        session_reset_peer(&client),
        SocketAddr::from(([127, 0, 0, 1], host_addr.port()))
    );
    assert_eq!(client.state(), session::State::EstablishedSession);
    client.send(&[note_on(60)]).unwrap();
    let received = next_event(&host, |e| match e {
        Event::Ump { packet, .. } => Some(*packet),
        _ => None,
    });
    assert_eq!(received, note_on(60));
}

/// A Host's `session_reset(peer)` completes at both ends as a `SessionReset` event.
/// Spec: m2-124/6.11#1
#[test]
fn a_hosts_session_reset_completes_at_both_ends() {
    let host = host(identity("Studio", "HOST-1"));
    let host_addr = host.local_addr().unwrap();
    let client = client(identity("Laptop", "CLIENT-1"), host_addr);
    established(&host);
    established(&client);

    host.session_reset(seen_as(&client)).unwrap();
    assert_eq!(session_reset_peer(&client).port(), host_addr.port());
    assert_eq!(session_reset_peer(&host), seen_as(&client));
    assert_eq!(
        host.state(seen_as(&client)),
        session::State::EstablishedSession
    );
}

/// The operations that talk to the peer answer `Closed` on a closed link; the reads still answer.
#[test]
fn the_operations_of_a_closed_link_answer_closed_and_its_reads_still_answer() {
    use tutti_network_midi_udp::Error;
    let host = host(identity("Studio", "HOST-1"));
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    established(&host);
    established(&client);
    let peer = seen_as(&client);

    host.close();
    assert!(matches!(host.accept(peer), Err(Error::Closed)));
    assert!(matches!(host.reject(peer), Err(Error::Closed)));
    assert!(matches!(host.close_session(peer), Err(Error::Closed)));
    assert!(matches!(host.session_reset(peer), Err(Error::Closed)));
    assert!(matches!(
        host.send(peer, &[note_on(60)]),
        Err(Error::Closed)
    ));
    assert_eq!(host.state(peer), session::State::Idle);
    assert_eq!(host.session_count(), 0);
    assert!(host.sessions().is_empty());

    next_event(&client, |e| matches!(e, Event::Closed { .. }).then_some(()));
    client.close();
    assert!(matches!(client.close_session(), Err(Error::Closed)));
    assert!(matches!(client.session_reset(), Err(Error::Closed)));
    assert!(matches!(client.send(&[note_on(60)]), Err(Error::Closed)));
    assert_eq!(client.state(), session::State::Idle);
    assert_eq!(client.remote(), None);
}

/// A link is `Send` and `Sync` in either role: every method takes `&self`.
#[test]
fn a_link_is_send_and_sync_in_either_role() {
    fn assert_traits<T: Send + Sync>() {}
    assert_traits::<NetworkLink<Client>>();
    assert_traits::<NetworkLink<Host>>();
    assert_traits::<Builder>();
    assert_traits::<tutti_network_midi_udp::Error>();
}

/// Yields until `done` holds, within the hang guard.
fn wait_until(mut done: impl FnMut() -> bool) {
    let end = OsInstant::now() + HANG_GUARD;
    while !done() {
        assert!(OsInstant::now() < end, "no change within the hang guard");
        std::thread::yield_now();
    }
}

/// A Host that is not read fills its one queue (3 entries) and then keeps the events of a
/// Session's life before the data: data past the cap is refused and counted `lost`, a `Closed`
/// evicts the oldest data event and is counted `evicted`, the order is the order they arrived in,
/// the times never go backwards and are no later than the link's clock, and `losses` is the one
/// figure.
/// Spec: m2-124/7.1#1
#[test]
fn a_host_that_is_not_read_keeps_its_sessions_life_before_data_past_its_cap() {
    let host = host_with(
        builder().admit_all().event_capacity(3),
        identity("Studio", "HOST-1"),
    );
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    let peer = seen_as(&client);
    wait_until(|| host.state(peer) == session::State::EstablishedSession);
    wait_until(|| client.state() == session::State::EstablishedSession);

    // `Established` and the first two UMP fill the queue; the other four are refused.
    for note in 60..66 {
        client.send(&[note_on(note)]).unwrap();
    }
    wait_until(|| host.losses().lost == 4);
    assert_eq!(host.losses(), Losses::lost(4));

    // The Bye evicts the oldest data event, the first UMP.
    client.close_session().unwrap();
    wait_until(|| host.losses().evicted == 1);
    let arrivals: Vec<_> = std::iter::from_fn(|| host.next_event()).collect();
    assert_eq!(host.losses(), Losses::lost(4) + Losses::evicted(1));
    assert!(matches!(arrivals[0].event, Event::Established { .. }));
    assert!(matches!(&arrivals[1].event, Event::Ump { packet, .. } if *packet == note_on(61)));
    assert!(matches!(arrivals[2].event, Event::Closed { .. }));
    assert_eq!(arrivals.len(), 3);
    assert!(arrivals.windows(2).all(|pair| pair[0].at <= pair[1].at));
    assert!(arrivals[2].at <= host.now());
}
