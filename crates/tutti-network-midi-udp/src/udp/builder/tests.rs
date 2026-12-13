use super::*;
use tutti_network_midi::authentication::Credentials;

const MS: fn(u64) -> Duration = Duration::from_millis;

/// A session built by hand from the figures a [`Builder::new`] documents: the figures
/// M2-124 gives (a 300 ms idle interval, section 7.2.1; a 300 ms repeat interval, section 6.2; a
/// 10 ms Retransmit Request delay, section 7.2.3; error recovery off) and this crate's choices
/// (a 2 s ping interval, a 6 s ping timeout, a 5 s repeat timeout, a 60 s pending timeout, a 2 s
/// idle interval limit, a 256-command out-of-order window, eight outstanding pings).
fn documented_session() -> SessionConfig {
    SessionConfig::new(
        PingInterval::new(MS(2_000)).unwrap(),
        PingTimeout::new(MS(6_000)).unwrap(),
        RepeatTimeout::new(MS(5_000)).unwrap(),
        PendingTimeout::new(MS(60_000)).unwrap(),
        IdleIntervalLimit::new(MS(2_000)).unwrap(),
        NonZeroU16::new(256).unwrap(),
        NonZeroUsize::new(8).unwrap(),
    )
    .fec(None)
    .retransmit_buffer(None)
    .retransmit_request_limit(None)
    .idle_interval(IdleInterval::new(MS(300)).unwrap())
    .retransmit_request_delay(RetransmitRequestDelay::new(MS(10)).unwrap())
    .repeat_delay(RepeatDelay::new(MS(300)).unwrap())
}

#[test]
fn a_new_builder_holds_the_documented_defaults() {
    let builder = Builder::new();
    assert_eq!(builder.session, documented_session());
    assert_eq!(
        builder.events,
        EventCapacity::new(NonZeroUsize::new(4096).unwrap())
    );
    assert_eq!(builder.max_sessions.get(), 16);
    assert_eq!(
        builder.auth_throttle,
        AuthThrottle::new(
            NonZeroU8::new(5).unwrap(),
            AuthFailureDelay::new(MS(100)).unwrap()
        )
    );
    assert_eq!(builder.waits.longest, MS(100));
    assert_eq!(builder.waits.shortest, MS(1));
    assert!(builder.socket.is_none());
}

/// A default that admits a Client or holds a secret would decide for the application.
#[test]
fn the_defaults_leave_admission_with_the_application_and_hold_no_secret() {
    let builder = Builder::new();
    assert_eq!(builder.admission, Admission::Invitation);
    assert_eq!(builder.credentials, Credentials::default());
}

#[test]
fn each_session_method_sets_its_own_figure() {
    let builder = Builder::new()
        .ping_interval(PingInterval::new(MS(1_100)).unwrap())
        .ping_timeout(PingTimeout::new(MS(3_300)).unwrap())
        .repeat_delay(RepeatDelay::new(MS(400)).unwrap())
        .repeat_timeout(RepeatTimeout::new(MS(2_200)).unwrap())
        .pending_timeout(PendingTimeout::new(MS(9_000)).unwrap())
        .idle_interval(IdleInterval::new(MS(20)).unwrap())
        .idle_interval_limit(IdleIntervalLimit::new(MS(700)).unwrap())
        .retransmit_request_delay(RetransmitRequestDelay::new(MS(25)).unwrap())
        .out_of_order_window(NonZeroU16::new(64).unwrap())
        .outstanding_pings(NonZeroUsize::new(3).unwrap())
        .fec(Some(Fec::new(NonZeroU8::new(2).unwrap())))
        .retransmit_buffer(Some(RetransmitBuffer::new(NonZeroUsize::new(32).unwrap())))
        .retransmit_request_limit(Some(RetransmitRequestLimit::new(
            NonZeroU8::new(4).unwrap(),
        )));
    let expected = SessionConfig::new(
        PingInterval::new(MS(1_100)).unwrap(),
        PingTimeout::new(MS(3_300)).unwrap(),
        RepeatTimeout::new(MS(2_200)).unwrap(),
        PendingTimeout::new(MS(9_000)).unwrap(),
        IdleIntervalLimit::new(MS(700)).unwrap(),
        NonZeroU16::new(64).unwrap(),
        NonZeroUsize::new(3).unwrap(),
    )
    .fec(Some(Fec::new(NonZeroU8::new(2).unwrap())))
    .retransmit_buffer(Some(RetransmitBuffer::new(NonZeroUsize::new(32).unwrap())))
    .retransmit_request_limit(Some(RetransmitRequestLimit::new(
        NonZeroU8::new(4).unwrap(),
    )))
    .idle_interval(IdleInterval::new(MS(20)).unwrap())
    .retransmit_request_delay(RetransmitRequestDelay::new(MS(25)).unwrap())
    .repeat_delay(RepeatDelay::new(MS(400)).unwrap());
    assert_eq!(builder.session, expected);
}

#[test]
fn each_other_method_sets_its_own_figure() {
    let secret = Credentials::default().secret("1234");
    let throttle = AuthThrottle::new(
        NonZeroU8::new(2).unwrap(),
        AuthFailureDelay::new(MS(250)).unwrap(),
    );
    let builder = Builder::new()
        .event_capacity(EventCapacity::new(NonZeroUsize::new(7).unwrap()))
        .credentials(secret.clone())
        .admission(Admission::SharedSecret("1234".into()))
        .max_sessions(NonZeroUsize::new(3).unwrap())
        .auth_throttle(throttle)
        .longest_wait(MS(40))
        .shortest_wait(MS(5));
    assert_eq!(
        builder.events,
        EventCapacity::new(NonZeroUsize::new(7).unwrap())
    );
    assert_eq!(builder.credentials, secret);
    assert_eq!(builder.admission, Admission::SharedSecret("1234".into()));
    assert_eq!(builder.max_sessions.get(), 3);
    assert_eq!(builder.auth_throttle, throttle);
    assert_eq!(
        (builder.waits.longest, builder.waits.shortest),
        (MS(40), MS(5))
    );
}

#[test]
fn a_given_socket_is_the_links_own() {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    let identity = identity("Studio", "HOST-1");
    // The address to bind is not used: nothing listens on port 1 afterwards.
    let (link, _loop) = Builder::new()
        .socket(socket)
        .host("127.0.0.1:1".parse().unwrap(), identity)
        .unwrap();
    assert_eq!(link.local_addr().unwrap(), address);
}

#[test]
fn a_zero_shortest_wait_is_refused_where_the_link_is_made() {
    let identity = identity("Studio", "HOST-1");
    let host = Builder::new()
        .shortest_wait(Duration::ZERO)
        .host("127.0.0.1:0".parse().unwrap(), identity)
        .unwrap_err();
    assert_eq!(host.kind(), io::ErrorKind::InvalidInput);
    let client = Builder::new()
        .shortest_wait(Duration::ZERO)
        .connect("127.0.0.1:9".parse().unwrap(), identity)
        .unwrap_err();
    assert_eq!(client.kind(), io::ErrorKind::InvalidInput);
}

/// A link binds a socket of the family of the Host it invites, on an ephemeral port.
#[test]
fn a_client_binds_an_ephemeral_socket_of_its_hosts_family() {
    let identity = identity("Laptop", "CLIENT-1");
    let (link, _loop) = NetworkLink::connect("127.0.0.1:9".parse().unwrap(), identity).unwrap();
    let local = link.local_addr().unwrap();
    assert!(local.is_ipv4() && local.port() != 0);
    if let Ok((link, _loop)) = NetworkLink::connect("[::1]:9".parse().unwrap(), identity) {
        let local = link.local_addr().unwrap();
        assert!(local.is_ipv6() && local.port() != 0);
    }
}

/// `connect` sends the Invitation itself: a Host's socket receives it with no loop running.
#[test]
fn connect_sends_the_invitation_before_it_returns() {
    let host = UdpSocket::bind("127.0.0.1:0").unwrap();
    host.set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let (link, _loop) =
        NetworkLink::connect(host.local_addr().unwrap(), identity("Laptop", "CLIENT-1")).unwrap();
    let mut udp_packet = [0u8; 2048];
    let (len, from) = host.recv_from(&mut udp_packet).unwrap();
    assert_eq!(
        &udp_packet[..4],
        b"MIDI",
        "M2-124 section 5.1: the signature"
    );
    assert_eq!(udp_packet[4], 0x01, "Table 3: the Invitation command code");
    assert!(len > 8);
    assert_eq!(from.port(), link.local_addr().unwrap().port());
}

/// The default Host binds the address it was given, and admits no one: it has no Session with a
/// Client that has not been accepted.
#[test]
fn a_default_host_binds_its_address_and_holds_no_session() {
    let (link, _loop) =
        NetworkLink::host("127.0.0.1:0".parse().unwrap(), identity("Studio", "HOST-1")).unwrap();
    assert!(link.local_addr().unwrap().ip().is_loopback());
    assert_eq!(link.with(|host, _| host.session_count()).unwrap(), 0);
}

fn identity(name: &str, id: &str) -> EndpointIdentity {
    use tutti_ump::stream::{EndpointName, ProductInstanceId};
    EndpointIdentity::new(
        EndpointName::new(name).unwrap(),
        ProductInstanceId::new(id).unwrap(),
    )
    .unwrap()
}
