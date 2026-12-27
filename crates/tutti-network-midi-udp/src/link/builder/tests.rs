use super::*;
use std::error::Error as _;
use std::num::{NonZeroU8, NonZeroU16, NonZeroUsize};
use tutti_network_midi::SessionConfig;
use tutti_network_midi::authentication::{Admission, Credentials, Username};
use tutti_network_midi::config::{
    AuthFailureDelay, AuthFailureLifetime, AuthThrottle, EventCapacity, IdleIntervalLimit,
    PendingTimeout, PingInterval, PingTimeout, RepeatDelay, RepeatTimeout, RetransmitRequestDelay,
};
use tutti_network_midi::ump_data::{Fec, IdleInterval, RetransmitBuffer, RetransmitRequestLimit};
use tutti_units::OutOfRange;

const MS: fn(u64) -> Duration = Duration::from_millis;

/// A session built by hand from the settings a [`Builder::new`] documents: the settings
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
fn a_new_builder_has_the_documented_defaults() {
    let builder = Builder::new();
    assert_eq!(builder.session().unwrap(), documented_session());
    assert_eq!(builder.events().unwrap(), EventCapacity::new(4096).unwrap());
    assert_eq!(builder.session().unwrap(), SessionConfig::default());
    assert_eq!(builder.events().unwrap(), EventCapacity::default());
    assert_eq!(builder.auth_throttle().unwrap(), AuthThrottle::default());
    assert_eq!(builder.max_sessions, None);
    assert_eq!(builder.waits.max, MS(100));
    assert_eq!(builder.waits.min, MS(1));
    assert!(builder.socket.is_none());
}

/// A default that admits a Client or has a secret would decide for the application.
#[test]
fn the_defaults_leave_admission_with_the_application_and_have_no_secret() {
    let builder = Builder::new();
    assert_eq!(builder.admission().unwrap(), Admission::Invitation);
    assert_eq!(builder.credentials().unwrap(), Credentials::default());
}

#[test]
fn each_session_method_sets_its_own_setting() {
    let builder = Builder::new()
        .ping_interval(MS(1_100))
        .ping_timeout(MS(3_300))
        .repeat_delay(MS(400))
        .repeat_timeout(MS(2_200))
        .pending_timeout(MS(9_000))
        .idle_interval(MS(20))
        .idle_interval_limit(MS(700))
        .retransmit_request_delay(MS(25))
        .out_of_order_window(64)
        .outstanding_pings(3)
        .fec(Some(2))
        .retransmit_buffer(Some(32))
        .retransmit_request_limit(Some(4));
    let expected = SessionConfig::new(
        PingInterval::new(MS(1_100)).unwrap(),
        PingTimeout::new(MS(3_300)).unwrap(),
        RepeatTimeout::new(MS(2_200)).unwrap(),
        PendingTimeout::new(MS(9_000)).unwrap(),
        IdleIntervalLimit::new(MS(700)).unwrap(),
        NonZeroU16::new(64).unwrap(),
        NonZeroUsize::new(3).unwrap(),
    )
    .fec(Some(Fec::new(2).unwrap()))
    .retransmit_buffer(Some(RetransmitBuffer::new(32).unwrap()))
    .retransmit_request_limit(Some(RetransmitRequestLimit::new(4).unwrap()))
    .idle_interval(IdleInterval::new(MS(20)).unwrap())
    .retransmit_request_delay(RetransmitRequestDelay::new(MS(25)).unwrap())
    .repeat_delay(RepeatDelay::new(MS(400)).unwrap());
    assert_eq!(builder.session().unwrap(), expected);
}

/// `None` turns an optional mechanism off again.
#[test]
fn none_turns_error_recovery_off_again() {
    let builder = Builder::new()
        .fec(Some(2))
        .retransmit_buffer(Some(32))
        .retransmit_request_limit(Some(4))
        .fec(None)
        .retransmit_buffer(None)
        .retransmit_request_limit(None);
    assert_eq!(builder.session().unwrap(), documented_session());
}

#[test]
fn each_other_method_sets_its_own_setting() {
    let builder = Builder::new()
        .event_capacity(7)
        .secret("1234")
        .shared_secret("5678")
        .max_sessions(3)
        .max_auth_failures(2)
        .auth_failure_delay(MS(250))
        .max_wait(MS(40))
        .min_wait(MS(5));
    assert_eq!(builder.events().unwrap(), EventCapacity::new(7).unwrap());
    assert_eq!(
        builder.credentials().unwrap(),
        Credentials::default().secret("1234")
    );
    assert_eq!(
        builder.admission().unwrap(),
        Admission::SharedSecret("5678".into())
    );
    assert_eq!(builder.max_sessions, Some(3));
    assert_eq!(builder.max_auth_failures, Some(2));
    assert_eq!(builder.auth_failure_delay, Some(MS(250)));
    assert_eq!((builder.waits.max, builder.waits.min), (MS(40), MS(5)));
}

/// The throttle a Host is made with has each setting given, and [`AuthThrottle`]'s own for the
/// rest.
#[test]
fn each_throttle_setting_reaches_the_throttle() {
    let five = NonZeroU8::new(5).unwrap();
    let plain = AuthThrottle::new(five, AuthFailureDelay::EXAMPLE);
    assert_eq!(Builder::new().auth_throttle().unwrap(), plain);

    let delay = AuthFailureDelay::new(MS(2_000)).unwrap();
    let lifetime = AuthFailureLifetime::new(MS(90_000)).unwrap();
    let peers = NonZeroU16::new(7).unwrap();
    let set = |builder: Builder| builder.auth_throttle().unwrap();
    assert_eq!(
        set(Builder::new().max_auth_failure_delay(MS(2_000))),
        plain.max_delay(delay)
    );
    assert_eq!(
        set(Builder::new().auth_failure_lifetime(MS(90_000))),
        plain.forget_after(lifetime)
    );
    assert_eq!(
        set(Builder::new().tracked_auth_peers(7)),
        plain.tracked_peers(peers)
    );
}

/// `admit_all`, `shared_secret` and `users` each replace the others: the last one called wins.
#[test]
fn the_last_admission_called_wins() {
    let user = "ada".parse::<Username>().unwrap();
    let users = Admission::Users([(user, "pw".into())].into());
    let builder = Builder::new().shared_secret("1").users([("ada", "pw")]);
    assert_eq!(builder.admission().unwrap(), users);
    let builder = builder.admit_all();
    assert_eq!(builder.admission().unwrap(), Admission::Open);
    let builder = builder.shared_secret("2");
    assert_eq!(
        builder.admission().unwrap(),
        Admission::SharedSecret("2".into())
    );
}

#[test]
fn a_user_and_a_secret_are_both_kept_by_a_client() {
    let credentials = Builder::new()
        .secret("1234")
        .user("ada", "pw")
        .credentials()
        .unwrap();
    assert_eq!(
        credentials,
        Credentials::default()
            .secret("1234")
            .user("ada".parse::<Username>().unwrap(), "pw")
    );
}

/// A username is checked where the link is made: the error names the setting and why, and
/// keeps the text type's error as its source.
#[test]
fn a_bad_username_fails_where_the_link_is_made_naming_its_setting() {
    let too_long = "u".repeat(989);
    let identity = identity("Laptop", "CLIENT-1");
    let cases = [
        (
            "user",
            Builder::new().user(&too_long, "pw"),
            "longer than 988 bytes",
        ),
        ("user", Builder::new().user("", "pw"), "must not be empty"),
        ("user", Builder::new().user("a\0b", "pw"), "NUL"),
        (
            "users",
            Builder::new().users([("ada", "pw"), (too_long.as_str(), "pw")]),
            "longer than 988 bytes",
        ),
    ];
    for (setting, builder, why) in cases {
        let error = if setting == "user" {
            builder.connect("127.0.0.1:9", identity).unwrap_err()
        } else {
            builder.host("127.0.0.1:0", identity).unwrap_err()
        };
        assert!(matches!(error, Error::InvalidInput { .. }));
        let message = error.to_string();
        assert!(message.starts_with(&format!("{setting}: ")), "{message}");
        assert!(message.contains(why), "{message}");
        assert!(error.source().is_some(), "{message}");
    }
    // The longest username is accepted.
    let longest = "u".repeat(988);
    assert!(
        Builder::new()
            .user(&longest, "pw")
            .connect("127.0.0.1:9", identity)
            .is_ok()
    );
}

/// A username is not checked by a role that does not use it.
#[test]
fn a_username_a_role_does_not_use_is_not_checked() {
    let too_long = "u".repeat(989);
    let identity = identity("Studio", "HOST-1");
    assert!(
        Builder::new()
            .user(&too_long, "pw")
            .host("127.0.0.1:0", identity)
            .is_ok()
    );
}

#[test]
fn a_given_socket_is_the_links_own() {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    let identity = identity("Studio", "HOST-1");
    // The address to bind is not used: nothing listens on port 1 afterwards.
    let link = Builder::new()
        .socket(socket)
        .host("127.0.0.1:1", identity)
        .unwrap();
    assert_eq!(link.local_addr().unwrap(), address);
}

#[test]
fn a_zero_min_wait_is_refused_where_the_link_is_made() {
    let identity = identity("Studio", "HOST-1");
    let host = Builder::new()
        .min_wait(Duration::ZERO)
        .host("127.0.0.1:0", identity)
        .unwrap_err();
    assert!(matches!(host, Error::InvalidInput { .. }));
    let client = Builder::new()
        .min_wait(Duration::ZERO)
        .connect("127.0.0.1:9", identity)
        .unwrap_err();
    assert!(matches!(client, Error::InvalidInput { .. }));
}

/// Every setting a link needs that a setter takes unchecked: the setting and a builder that
/// breaks its type's range or its count of at least one.
fn refused_settings() -> Vec<(&'static str, Builder)> {
    let hour_and_a_bit = Duration::from_secs(3_601);
    vec![
        (
            "ping_interval",
            Builder::new().ping_interval(Duration::ZERO),
        ),
        ("ping_timeout", Builder::new().ping_timeout(hour_and_a_bit)),
        ("repeat_delay", Builder::new().repeat_delay(Duration::ZERO)),
        (
            "repeat_timeout",
            Builder::new().repeat_timeout(hour_and_a_bit),
        ),
        (
            "pending_timeout",
            Builder::new().pending_timeout(Duration::ZERO),
        ),
        ("idle_interval", Builder::new().idle_interval(MS(301))),
        (
            "idle_interval_limit",
            Builder::new().idle_interval_limit(Duration::ZERO),
        ),
        (
            "retransmit_request_delay",
            Builder::new().retransmit_request_delay(hour_and_a_bit),
        ),
        ("out_of_order_window", Builder::new().out_of_order_window(0)),
        ("outstanding_pings", Builder::new().outstanding_pings(0)),
        ("fec", Builder::new().fec(Some(0))),
        (
            "retransmit_buffer",
            Builder::new().retransmit_buffer(Some(0)),
        ),
        (
            "retransmit_request_limit",
            Builder::new().retransmit_request_limit(Some(0)),
        ),
        ("event_capacity", Builder::new().event_capacity(0)),
    ]
}

/// A setting outside its range is no panic and no clamp: the link is not made, and the error
/// names the setting and the range and keeps the type's own error as its source.
#[test]
fn a_setting_out_of_range_fails_where_the_link_is_made_naming_its_setting() {
    for (setting, builder) in refused_settings() {
        let error = builder
            .connect("127.0.0.1:9", identity("Laptop", "CLIENT-1"))
            .unwrap_err();
        assert!(matches!(error, Error::InvalidInput { .. }), "{setting}");
        assert!(
            error.to_string().starts_with(&format!("{setting}: ")),
            "{setting}: {error}"
        );
        assert!(error.source().is_some(), "{setting} keeps its source");
    }
    for (setting, builder) in refused_settings() {
        let error = builder
            .host("127.0.0.1:0", identity("Studio", "HOST-1"))
            .unwrap_err();
        assert!(matches!(error, Error::InvalidInput { .. }), "{setting}");
        assert!(error.to_string().starts_with(&format!("{setting}: ")));
    }
}

/// The Host's own counts and delay are checked where the Host is made.
#[test]
fn a_hosts_setting_out_of_range_fails_where_the_host_is_made_naming_its_setting() {
    let hosts = [
        ("max_sessions", Builder::new().max_sessions(0)),
        ("max_auth_failures", Builder::new().max_auth_failures(0)),
        (
            "auth_failure_delay",
            Builder::new().auth_failure_delay(Duration::ZERO),
        ),
        (
            "max_auth_failure_delay",
            Builder::new().max_auth_failure_delay(Duration::ZERO),
        ),
        (
            "auth_failure_lifetime",
            Builder::new().auth_failure_lifetime(Duration::ZERO),
        ),
        ("tracked_auth_peers", Builder::new().tracked_auth_peers(0)),
    ];
    for (setting, builder) in hosts {
        let error = builder
            .host("127.0.0.1:0", identity("Studio", "HOST-1"))
            .unwrap_err();
        assert!(matches!(error, Error::InvalidInput { .. }), "{setting}");
        assert!(
            error.to_string().starts_with(&format!("{setting}: ")),
            "{setting}: {error}"
        );
    }
}

/// The message gives the range and the source is the range-checked type's own refusal.
#[test]
fn the_error_of_a_timer_gives_its_range_and_its_source_is_the_types_own() {
    let error = Builder::new()
        .ping_interval(Duration::ZERO)
        .connect("127.0.0.1:9", identity("Laptop", "CLIENT-1"))
        .unwrap_err();
    assert_eq!(error.to_string(), "ping_interval: within 1 ms..=1 h");
    let source = error.source().unwrap();
    assert_eq!(
        source.downcast_ref::<OutOfRange<PingInterval>>(),
        Some(&OutOfRange::<PingInterval>(Duration::ZERO))
    );
    let error = Builder::new()
        .fec(Some(0))
        .connect("127.0.0.1:9", identity("Laptop", "CLIENT-1"))
        .unwrap_err();
    assert_eq!(error.to_string(), "fec: a repeat count (at least 1)");
    assert_eq!(
        error.source().unwrap().downcast_ref::<OutOfRange<Fec>>(),
        Some(&OutOfRange::<Fec>(0))
    );
}

/// The settings reach the endpoint: an Invitation is repeated after the delay the builder was
/// given, not the 300 ms default.
#[test]
fn a_repeat_delay_override_reaches_the_client() {
    let link = Builder::new()
        .repeat_delay(MS(700))
        .connect("127.0.0.1:9", identity("Laptop", "CLIENT-1"))
        .unwrap();
    let (deadline, now) = link
        .with_endpoint(|client, now| (client.deadline(), now))
        .unwrap();
    let deadline = deadline.expect("the Invitation is repeated");
    assert!(deadline.as_micros() >= 700_000);
    assert!(deadline.as_micros() <= now.as_micros() + 700_000);
}

/// An address is anything `ToSocketAddrs` takes: a string, here for both ends.
#[test]
fn a_string_address_connects_and_hosts() {
    let host = NetworkLink::host("127.0.0.1:0", identity("Studio", "HOST-1")).unwrap();
    let port = host.local_addr().unwrap().port();
    let client =
        NetworkLink::connect(format!("127.0.0.1:{port}"), identity("Laptop", "CLIENT-1")).unwrap();
    assert!(
        client.local_addr().unwrap().ip().is_loopback()
            || client.local_addr().unwrap().ip().is_unspecified()
    );
    let via_builder = Builder::new()
        .connect(("127.0.0.1", port), identity("Laptop", "CLIENT-2"))
        .unwrap();
    assert!(via_builder.local_addr().unwrap().is_ipv4());
}

/// A host binds the first address of the list that binds.
#[test]
fn a_host_binds_the_first_resolved_address_that_binds() {
    // 192.0.2.1 is TEST-NET-1: no interface has it, so binding it fails.
    let unbindable: SocketAddr = "192.0.2.1:0".parse().unwrap();
    let loopback: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let addrs = [unbindable, loopback];
    let link = Builder::new()
        .host(&addrs[..], identity("Studio", "HOST-1"))
        .unwrap();
    assert!(link.local_addr().unwrap().ip().is_loopback());
}

/// A client takes the first address and binds a socket of its family.
#[test]
fn a_client_takes_the_first_resolved_address() {
    let first: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let second: SocketAddr = "[::1]:9".parse().unwrap();
    let addrs = [first, second];
    let link = Builder::new()
        .connect(&addrs[..], identity("Laptop", "CLIENT-1"))
        .unwrap();
    assert!(link.local_addr().unwrap().is_ipv4());
}

/// std's answer to a name with no address.
#[test]
fn no_resolved_address_is_invalid_input() {
    let none: &[SocketAddr] = &[];
    let client = Builder::new()
        .connect(none, identity("Laptop", "CLIENT-1"))
        .unwrap_err();
    assert!(matches!(client, Error::InvalidInput { .. }));
    let host = Builder::new()
        .host(none, identity("Studio", "HOST-1"))
        .unwrap_err();
    assert!(matches!(host, Error::InvalidInput { .. }));
}

/// A link binds a socket of the family of the Host it invites, on an ephemeral port.
#[test]
fn a_client_binds_an_ephemeral_socket_of_its_hosts_family() {
    let identity = identity("Laptop", "CLIENT-1");
    let link = NetworkLink::connect("127.0.0.1:9", identity).unwrap();
    let local = link.local_addr().unwrap();
    assert!(local.is_ipv4() && local.port() != 0);
    if let Ok(link) = NetworkLink::connect("[::1]:9", identity) {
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
    let link =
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
fn a_default_host_binds_its_address_and_has_no_session() {
    let link = NetworkLink::host("127.0.0.1:0", identity("Studio", "HOST-1")).unwrap();
    assert!(link.local_addr().unwrap().ip().is_loopback());
    assert_eq!(
        link.with_endpoint(|host, _| host.session_count()).unwrap(),
        0
    );
}

fn identity(name: &str, id: &str) -> EndpointIdentity {
    EndpointIdentity::new(name, id).unwrap()
}

/// A builder's secrets and passwords are not in its `Debug`.
#[test]
fn a_builders_debug_keeps_its_secrets() {
    let builder = Builder::new()
        .secret("client-secret")
        .user("alice", "client-password");
    let shared = Builder::new().shared_secret("host-secret");
    let users = Builder::new().users([("bob", "host-password")]);
    let printed = format!("{builder:?}{shared:?}{users:?}");
    for secret in [
        "client-secret",
        "client-password",
        "host-secret",
        "host-password",
    ] {
        assert!(!printed.contains(secret), "{secret} is printed");
    }
}
