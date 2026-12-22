//! Tests of the links of one concept: close.

use super::*;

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

/// Closing a Host's link sends a Bye to every Session it has, a pending Invitation included:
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

/// A Host that is closing starts no Session, and still answers what a device answers without one: a
/// stranger's Ping and Bye (M2-124 sections 8 and 6.16).
/// Spec: m2-124/6.16#1
#[test]
fn a_closing_host_answers_a_stranger_s_ping_and_bye_and_not_its_invitation() {
    // Table 8: two words, the first of them the Endpoint name, then the Product Instance Id.
    const INVITATION: &[u8] = b"MIDI\x01\x02\x01\x00A\x00\x00\x00B\x00\x00\x00";
    const PING: &[u8] = b"MIDI\x20\x01\x00\x00\x00\x00\x00\x07";
    const BYE: &[u8] = b"MIDI\xF0\x00\x00\x00";
    let socket = || {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_read_timeout(Some(HANG_GUARD)).unwrap();
        socket
    };
    // The first command of the next UDP packet (M2-124 Table 5), after the 4-byte signature.
    let command = |socket: &std::net::UdpSocket| {
        let mut buffer = [0u8; 2048];
        let (len, _) = socket.recv_from(&mut buffer).expect("a UDP packet");
        assert!(len >= 8 && &buffer[..4] == b"MIDI");
        buffer[4]
    };
    let host = builder()
        .admit_all()
        .repeat_timeout(Duration::from_secs(3600))
        .host("127.0.0.1:0", identity("Studio", "HOST-1"))
        .unwrap();
    let to = host.local_addr().unwrap();
    let (peer, stranger) = (socket(), socket());
    peer.send_to(INVITATION, to).unwrap();
    assert_eq!(command(&peer), 0x10, "an open Host accepts the Invitation");

    // `close` waits for the peer's Bye Reply, so it runs on a thread of the test.
    let closer = std::thread::spawn(move || host.close());
    while command(&peer) != 0xF0 {}
    // Loopback keeps the order: an answer to the Invitation would come first.
    for udp_packet in [INVITATION, PING, BYE] {
        stranger.send_to(udp_packet, to).unwrap();
    }
    assert_eq!(command(&stranger), 0x21, "the Ping Reply");
    assert_eq!(command(&stranger), 0xF1, "the Bye Reply");
    peer.send_to(b"MIDI\xF1\x00\x00\x00", to).unwrap();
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

/// A Host that closes a session ends it with "User terminated session" and has no Session with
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

/// The Bye reason of the first Bye Command in a UDP packet, or `None` if it has none.
fn bye_reason(udp_packet: &[u8]) -> Option<u8> {
    // The signature, then Command Packets of a header word and `words` payload words each.
    let mut commands = udp_packet.strip_prefix(b"MIDI")?;
    while let [code, words, rest @ ..] = commands {
        if *code == 0xF0 {
            // The Bye reason is the Command Specific Data 1 byte of the header (Table 26).
            return rest.first().copied();
        }
        commands = commands.get(4 * (1 + usize::from(*words))..)?;
    }
    None
}

/// A Client that gives up a pending Invitation ends it with a Bye whose reason is 0x80, Invitation
/// Canceled, not Power Down.
/// Spec: M2-124 6.4 and Table 27.
#[test]
fn a_client_closed_with_its_invitation_pending_sends_invitation_canceled() {
    let silent_host = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    silent_host.set_read_timeout(Some(HANG_GUARD)).unwrap();
    let client = Builder::new()
        .connect(
            silent_host.local_addr().unwrap(),
            identity("Laptop", "CLIENT-1"),
        )
        .unwrap();
    let client_addr = SocketAddr::from(([127, 0, 0, 1], client.local_addr().unwrap().port()));
    std::thread::scope(|scope| {
        let closer = scope.spawn(|| client.close());
        let mut buffer = [0; 1500];
        let reason = loop {
            let (len, _) = silent_host.recv_from(&mut buffer).unwrap();
            if let Some(reason) = bye_reason(&buffer[..len]) {
                break reason;
            }
        };
        assert_eq!(reason, 0x80);
        // The Host answers, which ends the Client's wait.
        silent_host
            .send_to(b"MIDI\xF1\x00\x00\x00", client_addr)
            .unwrap();
        closer.join().unwrap();
    });
}
