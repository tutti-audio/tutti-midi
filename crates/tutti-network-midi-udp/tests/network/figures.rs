//! The figures the tests and the bench run their endpoints with. M2-124 gives a few bounds and
//! leaves the rest to the application, so the crate has no defaults and every endpoint is built
//! from figures its caller chose; these are the caller's.

use std::num::{NonZeroU8, NonZeroU16, NonZeroUsize};
use std::time::Duration;
use tutti_network_midi::{
    AuthDelay, AuthThrottle, Client, CommandTimeout, Credentials, EndpointIdentity, EventCapacity,
    Fec, HostConfig, IdleInterval, IdleStop, LivenessTimeout, PendingTimeout, PingInterval,
    ReorderWait, RepeatInterval, RetransmitBuffer, RetransmitRequestLimit, SessionConfig,
};
use tutti_ump::Instant;

/// The longest a socket loop blocks in one read.
pub(crate) const LONGEST_WAIT: Duration = Duration::from_millis(100);

/// The shortest a socket loop blocks in one read.
pub(crate) const SHORTEST_WAIT: Duration = Duration::from_millis(1);

/// How many Clients a Host serves at once.
pub(crate) const MAX_SESSIONS: NonZeroUsize = NonZeroUsize::new(16).unwrap();

/// How many events an endpoint holds for the application; one that finds the queue full is
/// counted in the endpoint's losses.
pub(crate) const MAX_QUEUED_EVENTS: EventCapacity =
    EventCapacity::new(NonZeroUsize::new(4096).unwrap());

/// The session figures: two forward error correction repeats (M2-124 7.2.2's recommendation),
/// 256 commands kept for Retransmit Requests, up to five requests for a gap, a first Zero Length
/// UMP Data Command after 10 ms, a 10 ms reorder wait (7.2.3), a Ping after 2 s of silence and a
/// Bye for timeout after 6 s, a 500 ms repeat interval (6.2 recommends 300 ms to 2 s), a 5 s
/// command timeout, a 60 s pending timeout, idle declarations that stop at 2 s, a 256-command
/// reorder window and eight outstanding Pings.
///
/// # Panics
///
/// Never: every figure is within its type's range.
#[must_use]
pub(crate) fn session_config() -> SessionConfig {
    SessionConfig::new(
        PingInterval::new(Duration::from_millis(2_000)).expect("within 1 ms to 1 h"),
        LivenessTimeout::new(Duration::from_millis(6_000)).expect("within 1 ms to 1 h"),
        CommandTimeout::new(Duration::from_millis(5_000)).expect("within 1 ms to 1 h"),
        PendingTimeout::new(Duration::from_millis(60_000)).expect("within 1 ms to 1 h"),
        IdleStop::new(Duration::from_millis(2_000)).expect("within 1 ms to 1 h"),
        NonZeroU16::new(256).unwrap(),
        NonZeroUsize::new(8).unwrap(),
    )
    .fec(Some(Fec::new(NonZeroU8::new(2).unwrap())))
    .retransmit(Some(RetransmitBuffer::new(NonZeroUsize::new(256).unwrap())))
    .requests(Some(RetransmitRequestLimit::new(
        NonZeroU8::new(5).unwrap(),
    )))
    .idle_interval(
        IdleInterval::new(Duration::from_millis(10)).expect("10 ms is within 1 ms to 300 ms"),
    )
    .reorder_wait(ReorderWait::new(Duration::from_millis(10)).expect("within 1 ms to 1 h"))
    .repeat_interval(RepeatInterval::new(Duration::from_millis(500)).expect("within 1 ms to 1 h"))
}

/// A Client that fails authentication five times is ended; the first failure is answered after
/// 100 ms, the next after twice that and on (M2-124 6.7 suggests starting at 100 ms).
///
/// # Panics
///
/// Never: every figure is within its type's range.
#[must_use]
pub(crate) fn auth_throttle() -> AuthThrottle {
    AuthThrottle::new(
        NonZeroU8::new(5).unwrap(),
        AuthDelay::new(Duration::from_millis(100)).expect("within 1 ms to 1 h"),
    )
}

/// A Host of `identity` that accepts every Invitation, with [`MAX_SESSIONS`],
/// [`MAX_QUEUED_EVENTS`], [`session_config`] and [`auth_throttle`].
///
/// # Panics
///
/// Never: every figure is within its type's range.
#[must_use]
pub(crate) fn host_config(identity: EndpointIdentity) -> HostConfig {
    HostConfig::new(
        identity,
        MAX_SESSIONS,
        MAX_QUEUED_EVENTS,
        session_config(),
        auth_throttle(),
    )
}

/// A Client of `identity` that will invite the Host at `host` with `credentials`, with
/// [`MAX_QUEUED_EVENTS`] and [`session_config`].
///
/// # Panics
///
/// Never: every figure is within its type's range.
#[must_use]
pub(crate) fn client(
    identity: EndpointIdentity,
    credentials: Credentials,
    host: std::net::SocketAddr,
    now: Instant,
) -> Client {
    Client::new(
        identity,
        credentials,
        session_config(),
        host,
        MAX_QUEUED_EVENTS,
        now,
    )
}
