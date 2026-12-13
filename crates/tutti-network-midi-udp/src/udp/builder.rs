//! [`Builder`]: the figures a link needs before it exists.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::num::{NonZeroU8, NonZeroU16, NonZeroUsize};
use std::time::Duration;
use tutti_network_midi::authentication::{Admission, Credentials};
use tutti_network_midi::config::{
    AuthFailureDelay, AuthThrottle, EventCapacity, IdleIntervalLimit, PendingTimeout, PingInterval,
    PingTimeout, RepeatDelay, RepeatTimeout, RetransmitRequestDelay,
};
use tutti_network_midi::ump_data::{Fec, IdleInterval, RetransmitBuffer, RetransmitRequestLimit};
use tutti_network_midi::{Client, EndpointIdentity, Host, HostConfig, SessionConfig};

use super::{Clock, LinkLoop, NetworkLink, Waits};
use crate::OsNonceSource;

const EVENTS: NonZeroUsize = NonZeroUsize::new(4096).unwrap();
const MAX_SESSIONS: NonZeroUsize = NonZeroUsize::new(16).unwrap();
const AUTH_FAILURES: NonZeroU8 = NonZeroU8::new(5).unwrap();

/// The session figures of a new [`Builder`]. Each is this crate's choice, as M2-124 gives no
/// figure, except where the specification's own default of [`SessionConfig::new`] stands.
pub(super) fn default_session() -> SessionConfig {
    let ms = Duration::from_millis;
    SessionConfig::new(
        PingInterval::new(ms(2_000)).expect("2 s is within 1 ms..=1 h"),
        PingTimeout::new(ms(6_000)).expect("6 s is within 1 ms..=1 h"),
        RepeatTimeout::new(ms(5_000)).expect("5 s is within 1 ms..=1 h"),
        PendingTimeout::new(ms(60_000)).expect("60 s is within 1 ms..=1 h"),
        IdleIntervalLimit::new(ms(2_000)).expect("2 s is within 1 ms..=1 h"),
        NonZeroU16::new(256).expect("256 is not zero"),
        NonZeroUsize::new(8).expect("8 is not zero"),
    )
}

/// The throttle of a new [`Builder`]: the 100 ms of M2-124 section 6.7 and this crate's five
/// failures.
fn default_auth_throttle() -> AuthThrottle {
    AuthThrottle::new(
        AUTH_FAILURES,
        AuthFailureDelay::new(Duration::from_millis(100)).expect("100 ms is within 1 ms..=1 h"),
    )
}

/// Chooses the figures of a [`NetworkLink`] before it exists, then makes it with
/// [`connect`](Self::connect) or [`host`](Self::host).
///
/// [`NetworkLink::connect`] and [`NetworkLink::host`] use the defaults below. A builder is for a
/// link whose figures differ, in the shape of [`std::thread::Builder`] and
/// [`OpenOptions`](std::fs::OpenOptions): [`new`](Self::new), one chained method per figure, then
/// the finishing call.
///
/// Where M2-124 gives a figure or a recommendation the default is that figure, and the method
/// cites it. Where it gives none, the method says "this crate's choice; M2-124 gives no figure".
/// Forward error correction, retransmission and Retransmit Requests are off by default, as in
/// [`SessionConfig::new`]: turn them on for a network that loses UDP packets.
///
/// # Examples
///
/// A Client that keeps 512 sent commands for Retransmit Requests and waits for the Host at most
/// 50 ms at a time:
///
/// ```no_run
/// use std::num::{NonZeroU8, NonZeroUsize};
/// use std::time::Duration;
/// use tutti_network_midi::EndpointIdentity;
/// use tutti_network_midi::ump_data::{Fec, RetransmitBuffer, RetransmitRequestLimit};
/// use tutti_network_midi_udp::Builder;
/// use tutti_ump::stream::{EndpointName, ProductInstanceId};
///
/// let identity = EndpointIdentity::new(
///     EndpointName::new("Laptop").unwrap(),
///     ProductInstanceId::new("LAPTOP-1").unwrap(),
/// )
/// .unwrap();
/// let (link, link_loop) = Builder::new()
///     .fec(Some(Fec::new(NonZeroU8::new(2).unwrap())))
///     .retransmit_buffer(Some(RetransmitBuffer::new(NonZeroUsize::new(512).unwrap())))
///     .retransmit_request_limit(Some(RetransmitRequestLimit::new(NonZeroU8::new(5).unwrap())))
///     .longest_wait(Duration::from_millis(50))
///     .connect("192.168.1.20:5673".parse().unwrap(), identity)?;
/// # drop((link, link_loop));
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Debug)]
pub struct Builder {
    session: SessionConfig,
    events: EventCapacity,
    credentials: Credentials,
    admission: Admission,
    max_sessions: NonZeroUsize,
    auth_throttle: AuthThrottle,
    waits: Waits,
    socket: Option<UdpSocket>,
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    /// Creates a builder with every figure at its default; each method below states its own.
    #[must_use]
    pub fn new() -> Self {
        Self {
            session: default_session(),
            events: EventCapacity::new(EVENTS),
            credentials: Credentials::default(),
            admission: Admission::Invitation,
            max_sessions: MAX_SESSIONS,
            auth_throttle: default_auth_throttle(),
            waits: Waits {
                longest: Duration::from_millis(100),
                shortest: Duration::from_millis(1),
            },
            socket: None,
        }
    }

    /// Sets how long a peer is silent before a Ping is sent (M2-124 section 6.13).
    ///
    /// The default is 2 s: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn ping_interval(mut self, interval: PingInterval) -> Self {
        self.session = self.session.ping_interval(interval);
        self
    }

    /// Sets how long a peer is silent before the Session is ended with a Bye for Timeout
    /// (M2-124 section 6.13).
    ///
    /// The default is 6 s: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn ping_timeout(mut self, timeout: PingTimeout) -> Self {
        self.session = self.session.ping_timeout(timeout);
        self
    }

    /// Sets the delay between the repeats of an Invitation, Session Reset or Bye (M2-124 section
    /// 6.2).
    ///
    /// The default is 300 ms, the shortest delay M2-124 section 6.2 recommends ("a delay between
    /// 300ms and 2 seconds").
    #[must_use]
    pub fn repeat_delay(mut self, interval: RepeatDelay) -> Self {
        self.session = self.session.repeat_delay(interval);
        self
    }

    /// Sets how long an Invitation, Session Reset or Bye is repeated before the endpoint gives
    /// up (M2-124 section 6.2). It is also how long [`NetworkLink::close`] waits for each Bye
    /// Reply (section 6.16) before [`LinkLoop::run`] returns.
    ///
    /// The default is 5 s: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn repeat_timeout(mut self, timeout: RepeatTimeout) -> Self {
        self.session = self.session.repeat_timeout(timeout);
        self
    }

    /// Sets how long a Client waits for an Invitation Reply: Accepted after the Host said it was
    /// Pending, and how long a Host holds an authentication request or a pending Invitation open (M2-124 section
    /// 6.4).
    ///
    /// The default is 60 s: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn pending_timeout(mut self, timeout: PendingTimeout) -> Self {
        self.session = self.session.pending_timeout(timeout);
        self
    }

    /// Sets how long after sending data the first Zero Length UMP Data Command follows
    /// (M2-124 section 7.2.1).
    ///
    /// The default is 300 ms, the longest M2-124 section 7.2.1 allows.
    #[must_use]
    pub fn idle_interval(mut self, interval: IdleInterval) -> Self {
        self.session = self.session.idle_interval(interval);
        self
    }

    /// Sets the interval past which the Zero Length UMP Data Commands of an idle period stop
    /// (M2-124 section 7.2.1 leaves it to the Sender).
    ///
    /// The default is 2 s: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn idle_interval_limit(mut self, limit: IdleIntervalLimit) -> Self {
        self.session = self.session.idle_interval_limit(limit);
        self
    }

    /// Sets how long a missing sequence number is waited for before a Retransmit Request asks
    /// for it (M2-124 section 7.2.3).
    ///
    /// The default is 10 ms, the delay M2-124 section 7.2.3 suggests.
    #[must_use]
    pub fn retransmit_request_delay(mut self, delay: RetransmitRequestDelay) -> Self {
        self.session = self.session.retransmit_request_delay(delay);
        self
    }

    /// Sets how many sequence numbers ahead of the expected one a command may be and still wait
    /// for the commands between; past it the gap is given up at once (M2-124 section 7.2.3).
    ///
    /// The default is 256: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn out_of_order_window(mut self, window: NonZeroU16) -> Self {
        self.session = self.session.out_of_order_window(window);
        self
    }

    /// Sets how many Pings may be unanswered before the oldest is forgotten (M2-124 section
    /// 6.13).
    ///
    /// The default is 8: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn outstanding_pings(mut self, count: NonZeroUsize) -> Self {
        self.session = self.session.outstanding_pings(count);
        self
    }

    /// Sets whether, and how far, each new UMP Data Command carries earlier ones again
    /// (forward error correction, M2-124 section 7.2.2).
    ///
    /// The default is `None`, off, as in [`SessionConfig::new`]. M2-124 section 7.2.2 recommends
    /// two repeats where it is on.
    #[must_use]
    pub fn fec(mut self, fec: Option<Fec>) -> Self {
        self.session = self.session.fec(fec);
        self
    }

    /// Sets whether this end answers Retransmit Requests, and how many sent UMP Data Commands
    /// it keeps to do so (M2-124 section 7.2.3).
    ///
    /// The default is `None`, off, as in [`SessionConfig::new`].
    #[must_use]
    pub fn retransmit_buffer(mut self, buffer: Option<RetransmitBuffer>) -> Self {
        self.session = self.session.retransmit_buffer(buffer);
        self
    }

    /// Sets whether this end asks for missing commands, and how many Retransmit Requests it
    /// sends for one gap before giving it up as lost (M2-124 section 7.2.3).
    ///
    /// The default is `None`, off, as in [`SessionConfig::new`].
    #[must_use]
    pub fn retransmit_request_limit(mut self, limit: Option<RetransmitRequestLimit>) -> Self {
        self.session = self.session.retransmit_request_limit(limit);
        self
    }

    /// Sets how many events the link keeps for [`next_event`](NetworkLink::next_event); an event
    /// that finds the queue full is discarded and counted in
    /// [`losses`](NetworkLink::losses).
    ///
    /// The default is 4096: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn event_capacity(mut self, capacity: EventCapacity) -> Self {
        self.events = capacity;
        self
    }

    /// Sets the secrets a Client answers a challenge with (M2-124 sections 6.7 to 6.10). Only
    /// [`connect`](Self::connect) uses it.
    ///
    /// The default is [`Credentials::default`]: the Client holds no secret and cannot answer a
    /// challenge.
    #[must_use]
    pub fn credentials(mut self, credentials: Credentials) -> Self {
        self.credentials = credentials;
        self
    }

    /// Sets how a Host decides whether an Invitation becomes a Session. Only
    /// [`host`](Self::host) uses it.
    ///
    /// The default is [`Admission::Invitation`]: every Invitation is reported as an
    /// [`Event::Invitation`](tutti_network_midi::Event::Invitation) that the application answers
    /// with [`accept`](NetworkLink::accept) or [`reject`](NetworkLink::reject), so no Client
    /// is admitted by default. M2-124 section 6.4 leaves the decision to the Host.
    #[must_use]
    pub fn admission(mut self, admission: Admission) -> Self {
        self.admission = admission;
        self
    }

    /// Sets the most Clients that can have a Session with a Host at once (M2-124 section 3.2).
    /// Only [`host`](Self::host) uses it.
    ///
    /// The default is 16: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn max_sessions(mut self, max_sessions: NonZeroUsize) -> Self {
        self.max_sessions = max_sessions;
        self
    }

    /// Sets how a Host delays and finally refuses a Client that answers a challenge wrongly
    /// (M2-124 section 6.7). Only [`host`](Self::host) uses it.
    ///
    /// The default refuses a Client after 5 failures, delaying the first answer by 100 ms and
    /// each later one by twice as long. The 100 ms is M2-124 section 6.7's suggestion; the 5 is
    /// this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn auth_throttle(mut self, throttle: AuthThrottle) -> Self {
        self.auth_throttle = throttle;
        self
    }

    /// Sets the longest [`LinkLoop::run`] waits for a UDP packet in one read. It is also how late
    /// the loop notices a deadline or a close if the UDP packet that wakes it is lost.
    ///
    /// The default is 100 ms: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn longest_wait(mut self, wait: Duration) -> Self {
        self.waits.longest = wait;
        self
    }

    /// Sets the shortest [`LinkLoop::run`] waits for a UDP packet in one read, so a timer that is
    /// due again at once does not make the loop spin. It must not be zero: the socket refuses a
    /// zero read timeout, and [`connect`](Self::connect) and [`host`](Self::host) return
    /// [`InvalidInput`](io::ErrorKind::InvalidInput).
    ///
    /// The default is 1 ms: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn shortest_wait(mut self, wait: Duration) -> Self {
        self.waits.shortest = wait;
        self
    }

    /// Uses `socket`, which must already be bound, in place of binding one. It is the address
    /// the peer sees. For [`host`](Self::host), whose `bind_addr` is then not bound, it is the
    /// port the Host listens on and sends from (M2-124 section 3.2).
    #[must_use]
    pub fn socket(mut self, socket: UdpSocket) -> Self {
        self.socket = Some(socket);
        self
    }

    /// Makes a Client link that invites the Host at `host_addr` as `identity`, and sends the
    /// Invitation.
    ///
    /// Unless [`socket`](Self::socket) gave one, the link binds a UDP socket to an ephemeral
    /// port of the address family of `host_addr`. It counts time from its own origin, which it
    /// takes here. Returns the link and the [`LinkLoop`] to run on a thread.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](io::ErrorKind::InvalidInput) if the shortest wait is zero, otherwise
    /// the error from binding the socket or sending the Invitation.
    pub fn connect(
        self,
        host_addr: SocketAddr,
        identity: EndpointIdentity,
    ) -> io::Result<(NetworkLink<Client>, LinkLoop<Client>)> {
        self.check()?;
        let socket = match self.socket {
            Some(socket) => socket,
            None => UdpSocket::bind(SocketAddr::new(unspecified_of(host_addr), 0))?,
        };
        let clock = Clock::new();
        let client = Client::new(
            identity,
            self.credentials,
            self.session,
            host_addr,
            self.events,
            clock.now(),
        );
        let (link, link_loop) = NetworkLink::over(socket, clock, client, self.waits);
        link.with(|client, now| client.connect(now))?;
        Ok((link, link_loop))
    }

    /// Makes a Host link that listens on `bind_addr` as `identity`, with CryptoNonces from the
    /// operating system ([`OsNonceSource`]).
    ///
    /// Unless [`socket`](Self::socket) gave one, the link binds a UDP socket to `bind_addr`; a
    /// given socket is used as it is and `bind_addr` is ignored. It counts time from its own
    /// origin, which it takes here. Returns the link and the [`LinkLoop`] to run on a thread.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](io::ErrorKind::InvalidInput) if the shortest wait is zero, otherwise
    /// the error from binding the socket.
    pub fn host(
        self,
        bind_addr: SocketAddr,
        identity: EndpointIdentity,
    ) -> io::Result<(NetworkLink<Host>, LinkLoop<Host>)> {
        self.check()?;
        let socket = match self.socket {
            Some(socket) => socket,
            None => UdpSocket::bind(bind_addr)?,
        };
        let config = HostConfig::new(
            identity,
            self.admission,
            self.max_sessions,
            self.events,
            self.session,
            self.auth_throttle,
        );
        let host = Host::new(config, OsNonceSource);
        Ok(NetworkLink::over(socket, Clock::new(), host, self.waits))
    }

    /// Refuses figures the loop cannot run with.
    fn check(&self) -> io::Result<()> {
        if self.waits.shortest.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the shortest wait of the loop must not be zero",
            ));
        }
        Ok(())
    }
}

/// The unspecified address of `addr`'s family, which a socket binds to take whichever local
/// address the route to `addr` uses.
const fn unspecified_of(addr: SocketAddr) -> IpAddr {
    match addr {
        SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    }
}

#[cfg(test)]
mod tests;
