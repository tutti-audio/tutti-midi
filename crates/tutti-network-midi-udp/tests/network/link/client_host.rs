//! Tests of the links of one concept: a Client and a Host.

use super::*;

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

/// A device that serves a Client and is a Client of another Host at once,
/// each role on its own socket and both under one identity.
/// Spec: m2-124/9#1
#[test]
fn a_device_is_a_host_of_one_client_and_a_client_of_another_host_on_two_ports() {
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

/// A Host keeps the one port it bound for as long as it lives: the address is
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
        SessionConfig::default(),
        host.local_addr().unwrap(),
        Default::default(),
        now,
    );
    laptop.connect(now);
    let invitation = laptop.next_transmit().unwrap();
    peer.send_to(&invitation.udp_packet, invitation.destination)
        .unwrap();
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
    let mut received = Vec::new();
    let hang_guard = OsInstant::now() + HANG_GUARD;
    while received.is_empty() {
        assert!(OsInstant::now() < hang_guard, "the UMP never arrived");
        received.extend(host.next_event().map(|arrival| arrival.event));
        std::thread::yield_now();
    }
    assert!(matches!(&received[..], [Event::Ump { packet, .. }] if *packet == note_on(60)));
    assert!(
        host.next_event().is_none(),
        "a taken event is not read again"
    );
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

/// An event comes with the time the endpoint queued it, a reading of the link's clock: not after
/// the link's clock when the event is read, and the times of the events of one link never go
/// backwards.
#[test]
fn the_events_of_a_link_carry_times_of_its_clock_that_never_go_backwards() {
    let host = host(identity("Studio", "HOST-1"));
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    let mut times = Vec::new();
    loop {
        while let Some(arrival) = client.next_event() {
            assert!(arrival.queued_at <= client.now());
            times.push(arrival.queued_at);
            if matches!(arrival.event, Event::Established { .. }) {
                assert!(times.windows(2).all(|pair| pair[0] <= pair[1]), "{times:?}");
                return;
            }
        }
        client
            .woken
            .recv_timeout(HANG_GUARD)
            .expect("no event within the hang guard");
    }
}
