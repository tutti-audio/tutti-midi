//! [`Builder`]: the figures a link needs before it exists.

use std::error::Error as StdError;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::num::TryFromIntError;
use std::sync::Arc;
use std::time::Duration;
use tutti_network_midi::authentication::{Admission, Credentials, Username};
use tutti_network_midi::config::{
    AuthFailureDelay, AuthThrottle, EventCapacity, IdleIntervalLimit, PendingTimeout, PingInterval,
    PingTimeout, RepeatDelay, RepeatTimeout, RetransmitRequestDelay,
};
use tutti_network_midi::ump_data::{Fec, IdleInterval, RetransmitBuffer, RetransmitRequestLimit};
use tutti_network_midi::{Client, EndpointIdentity, Host, HostConfig, SessionConfig};
use tutti_ump::unicode::BoundedTextError;
use tutti_units::{OutOfRange, RangeChecked};

use super::{Clock, Figures, NetworkLink, Notify, Waits};
use crate::{Error, OsNonceSource};

const fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// `raw` as the range-checked `T` of `setting`, or an [`Error::InvalidInput`] that names the
/// setting and `T`'s range and keeps the type's own error as its source.
fn checked<T>(setting: &'static str, raw: T::Raw) -> Result<T, Error>
where
    T: RangeChecked + TryFrom<T::Raw, Error = OutOfRange<T>> + 'static,
    OutOfRange<T>: StdError + Send + Sync,
{
    T::try_from(raw).map_err(|source| Error::refused(setting, T::RANGE, source))
}

/// `text` as the [`Username`] of `setting`, or an [`Error::InvalidInput`] that names the setting
/// and keeps the text type's error as its source.
fn username(setting: &'static str, text: &str) -> Result<Username, Error> {
    text.parse().map_err(|source: BoundedTextError| {
        let rule = match source {
            BoundedTextError::TooLong { max } => format!("username longer than {max} bytes"),
            BoundedTextError::TooShort { .. } => "username is empty".to_owned(),
            BoundedTextError::Nul => "username holds a NUL".to_owned(),
            BoundedTextError::Bom => "username starts with a byte order mark".to_owned(),
            _ => "username is not valid".to_owned(),
        };
        Error::refused(setting, rule, source)
    })
}

/// How a Host decides whether an Invitation becomes a Session, as the strings the application gave.
#[derive(Debug)]
enum Admit {
    Invitation,
    All,
    SharedSecret(String),
    Users(Vec<(String, String)>),
}

/// `raw` as the `NonZero` type `N` of `setting`, or an [`Error::InvalidInput`] that names the
/// setting and keeps the conversion's error as its source.
fn non_zero<N, R>(setting: &'static str, raw: R) -> Result<N, Error>
where
    N: TryFrom<R, Error = TryFromIntError>,
{
    N::try_from(raw).map_err(|source| Error::refused(setting, "at least 1", source))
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
/// [`SessionConfig::new`]: turn them on for a network that loses UDP packets, and off again with
/// `None`.
///
/// A timer takes a [`Duration`] and a count takes its plain integer. Nothing is checked until
/// [`connect`](Self::connect) or [`host`](Self::host): a timer outside the range of its type
/// (1 ms to 1 h, or the limit its method names) or a count of zero fails there with an
/// [`Error::InvalidInput`] whose message names the setting and its range, and whose
/// [`source`](std::error::Error::source) is the type's own error. A secret, a username and a
/// password are given as `&str`; a username that is empty, holds a NUL or a leading Byte Order Mark,
/// or is longer than 988 bytes fails the same way.
///
/// A setting that does not apply to the link's role is ignored: [`secret`](Self::secret) and
/// [`user`](Self::user) are for [`connect`](Self::connect), and
/// [`admit_all`](Self::admit_all), [`shared_secret`](Self::shared_secret),
/// [`users`](Self::users), [`max_sessions`](Self::max_sessions),
/// [`max_auth_failures`](Self::max_auth_failures) and
/// [`auth_failure_delay`](Self::auth_failure_delay) for [`host`](Self::host).
///
/// `Builder` is `Send` and `Sync`.
///
/// # Examples
///
/// A Client that keeps 512 sent commands for Retransmit Requests and waits for the Host at most
/// 50 ms at a time:
///
/// ```no_run
/// use std::time::Duration;
/// use tutti_network_midi::EndpointIdentity;
/// use tutti_network_midi_udp::Builder;
///
/// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
/// let link = Builder::new()
///     .fec(Some(2))
///     .retransmit_buffer(Some(512))
///     .retransmit_request_limit(Some(5))
///     .longest_wait(Duration::from_millis(50))
///     .connect("192.168.1.20:5673", identity)?;
/// # drop(link);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// A Host that admits the Clients that know a shared secret, and a Client that knows it:
///
/// ```no_run
/// use tutti_network_midi::EndpointIdentity;
/// use tutti_network_midi_udp::Builder;
///
/// let host = Builder::new()
///     .shared_secret("1234")
///     .host("0.0.0.0:5673", EndpointIdentity::new("Studio", "HOST-1")?)?;
/// let client = Builder::new()
///     .secret("1234")
///     .connect("192.168.1.20:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
/// # drop((host, client));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct Builder {
    ping_interval: Duration,
    ping_timeout: Duration,
    repeat_delay: Duration,
    repeat_timeout: Duration,
    pending_timeout: Duration,
    idle_interval: Duration,
    idle_interval_limit: Duration,
    retransmit_request_delay: Duration,
    out_of_order_window: u16,
    outstanding_pings: usize,
    fec: Option<u8>,
    retransmit_buffer: Option<usize>,
    retransmit_request_limit: Option<u8>,
    event_capacity: usize,
    secret: Option<String>,
    user: Option<(String, String)>,
    admit: Admit,
    max_sessions: usize,
    max_auth_failures: u8,
    auth_failure_delay: Duration,
    waits: Waits,
    scheduled_capacity: usize,
    notify: Option<Notify>,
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
            ping_interval: ms(2_000),
            ping_timeout: ms(6_000),
            repeat_delay: ms(300),
            repeat_timeout: ms(5_000),
            pending_timeout: ms(60_000),
            idle_interval: ms(300),
            idle_interval_limit: ms(2_000),
            retransmit_request_delay: ms(10),
            out_of_order_window: 256,
            outstanding_pings: 8,
            fec: None,
            retransmit_buffer: None,
            retransmit_request_limit: None,
            event_capacity: 4096,
            secret: None,
            user: None,
            admit: Admit::Invitation,
            max_sessions: 16,
            max_auth_failures: 5,
            auth_failure_delay: ms(100),
            waits: Waits {
                longest: ms(100),
                shortest: ms(1),
            },
            scheduled_capacity: 1024,
            notify: None,
            socket: None,
        }
    }

    /// Sets how long a peer is silent before a Ping is sent (M2-124 section 6.13).
    ///
    /// The default is 2 s: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn ping_interval(mut self, interval: Duration) -> Self {
        self.ping_interval = interval;
        self
    }

    /// Sets how long a peer is silent before the Session is ended with a Bye for Timeout
    /// (M2-124 section 6.13).
    ///
    /// The default is 6 s: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn ping_timeout(mut self, timeout: Duration) -> Self {
        self.ping_timeout = timeout;
        self
    }

    /// Sets the delay between the repeats of an Invitation, Session Reset or Bye (M2-124 section
    /// 6.2).
    ///
    /// The default is 300 ms, the shortest delay M2-124 section 6.2 recommends ("a delay between
    /// 300ms and 2 seconds").
    #[must_use]
    pub fn repeat_delay(mut self, interval: Duration) -> Self {
        self.repeat_delay = interval;
        self
    }

    /// Sets how long an Invitation, Session Reset or Bye is repeated before the endpoint gives
    /// up (M2-124 section 6.2). It is also how long [`NetworkLink::close`] waits for each Bye
    /// Reply (section 6.16) before it returns. Dropping the link does not wait.
    ///
    /// The default is 5 s: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn repeat_timeout(mut self, timeout: Duration) -> Self {
        self.repeat_timeout = timeout;
        self
    }

    /// Sets how long a Client waits for an Invitation Reply: Accepted after the Host said it was
    /// Pending, and how long a Host holds an authentication request or a pending Invitation open (M2-124 section
    /// 6.4).
    ///
    /// The default is 60 s: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn pending_timeout(mut self, timeout: Duration) -> Self {
        self.pending_timeout = timeout;
        self
    }

    /// Sets how long after sending data the first Zero Length UMP Data Command follows
    /// (M2-124 section 7.2.1).
    ///
    /// The default is 300 ms, the longest M2-124 section 7.2.1 allows.
    #[must_use]
    pub fn idle_interval(mut self, interval: Duration) -> Self {
        self.idle_interval = interval;
        self
    }

    /// Sets the interval past which the Zero Length UMP Data Commands of an idle period stop
    /// (M2-124 section 7.2.1 leaves it to the Sender).
    ///
    /// The default is 2 s: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn idle_interval_limit(mut self, limit: Duration) -> Self {
        self.idle_interval_limit = limit;
        self
    }

    /// Sets how long a missing sequence number is waited for before a Retransmit Request asks
    /// for it (M2-124 section 7.2.3).
    ///
    /// The default is 10 ms, the delay M2-124 section 7.2.3 suggests.
    #[must_use]
    pub fn retransmit_request_delay(mut self, delay: Duration) -> Self {
        self.retransmit_request_delay = delay;
        self
    }

    /// Sets how many sequence numbers ahead of the expected one a command may be and still wait
    /// for the commands between; past it the gap is given up at once (M2-124 section 7.2.3).
    ///
    /// The default is 256: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn out_of_order_window(mut self, window: u16) -> Self {
        self.out_of_order_window = window;
        self
    }

    /// Sets how many Pings may be unanswered before the oldest is forgotten (M2-124 section
    /// 6.13).
    ///
    /// The default is 8: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn outstanding_pings(mut self, count: usize) -> Self {
        self.outstanding_pings = count;
        self
    }

    /// Sets whether, and how far, each new UMP Data Command carries earlier ones again
    /// (forward error correction, M2-124 section 7.2.2).
    ///
    /// The default is `None`, off, as in [`SessionConfig::new`]. M2-124 section 7.2.2 recommends
    /// two repeats where it is on.
    #[must_use]
    pub fn fec(mut self, repeats: Option<u8>) -> Self {
        self.fec = repeats;
        self
    }

    /// Sets whether this end answers Retransmit Requests, and how many sent UMP Data Commands
    /// it keeps to do so (M2-124 section 7.2.3).
    ///
    /// The default is `None`, off, as in [`SessionConfig::new`].
    #[must_use]
    pub fn retransmit_buffer(mut self, commands: Option<usize>) -> Self {
        self.retransmit_buffer = commands;
        self
    }

    /// Sets whether this end asks for missing commands, and how many Retransmit Requests it
    /// sends for one gap before giving it up as lost (M2-124 section 7.2.3).
    ///
    /// The default is `None`, off, as in [`SessionConfig::new`].
    #[must_use]
    pub fn retransmit_request_limit(mut self, requests: Option<u8>) -> Self {
        self.retransmit_request_limit = requests;
        self
    }

    /// Sets how many events the link keeps for [`next_event`](NetworkLink::next_event): the one
    /// bounded queue, whose room is taken when the link is made. An event that finds it full is
    /// dropped and counted in [`losses`](NetworkLink::losses): a data event (`Ump`,
    /// `UmpDataLost`, `SessionReset`, `Nak`) is refused, and an event of a Session's life
    /// (`Established`, `Invitation`, `Closed`, `AuthenticationFailed`, `CryptoNonceError`) evicts
    /// the oldest data event, or the oldest event when none is data. The endpoint's own queue
    /// takes the same figure but is emptied at every call.
    ///
    /// The default is 4096: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn event_capacity(mut self, events: usize) -> Self {
        self.event_capacity = events;
        self
    }

    /// Sets the shared secret a Client answers a challenge with (M2-124 sections 6.7 to 6.9). Only
    /// [`connect`](Self::connect) uses it; a Host ignores it.
    ///
    /// It can be combined with [`user`](Self::user): the Client then answers whichever challenge
    /// the Host sends. By default the Client holds no secret and cannot answer a challenge.
    #[must_use]
    pub fn secret(mut self, secret: &str) -> Self {
        self.secret = Some(secret.to_owned());
        self
    }

    /// Sets the username and password a Client answers a user authentication challenge with
    /// (M2-124 section 6.10). Only [`connect`](Self::connect) uses it; a Host ignores it.
    ///
    /// A username that is empty, holds a NUL or a leading Byte Order Mark, or is longer than 988
    /// bytes is refused where the link is made. By default the Client holds no user.
    #[must_use]
    pub fn user(mut self, username: &str, password: &str) -> Self {
        self.user = Some((username.to_owned(), password.to_owned()));
        self
    }

    /// Makes a Host admit every Client that invites it, with no authentication and no answer from
    /// the application. Only [`host`](Self::host) uses it; a Client ignores it.
    ///
    /// [`admit_all`](Self::admit_all), [`shared_secret`](Self::shared_secret) and
    /// [`users`](Self::users) each replace the others: the last one called wins. When none is
    /// called, every Invitation is reported as an
    /// [`Event::Invitation`](tutti_network_midi::Event::Invitation) that the application answers
    /// with [`accept`](NetworkLink::accept) or [`reject`](NetworkLink::reject), so no Client is
    /// admitted by default. M2-124 section 6.4 leaves the decision to the Host.
    #[must_use]
    pub fn admit_all(mut self) -> Self {
        self.admit = Admit::All;
        self
    }

    /// Makes a Host admit the Clients that answer an authentication challenge with `secret`
    /// (M2-124 sections 6.7 to 6.9). Only [`host`](Self::host) uses it; a Client ignores it.
    ///
    /// The last of [`admit_all`](Self::admit_all), this and [`users`](Self::users) wins.
    #[must_use]
    pub fn shared_secret(mut self, secret: &str) -> Self {
        self.admit = Admit::SharedSecret(secret.to_owned());
        self
    }

    /// Makes a Host admit the Clients that answer a user authentication challenge with one of
    /// these `(username, password)` pairs (M2-124 section 6.10). Only [`host`](Self::host) uses
    /// it; a Client ignores it.
    ///
    /// A username that is empty, holds a NUL or a leading Byte Order Mark, or is longer than 988
    /// bytes is refused where the link is made. The last of [`admit_all`](Self::admit_all),
    /// [`shared_secret`](Self::shared_secret) and this wins.
    #[must_use]
    pub fn users<'a>(mut self, users: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        self.admit = Admit::Users(
            users
                .into_iter()
                .map(|(username, password)| (username.to_owned(), password.to_owned()))
                .collect(),
        );
        self
    }

    /// Sets the most Clients that can have a Session with a Host at once (M2-124 section 3.2).
    /// Only [`host`](Self::host) uses it.
    ///
    /// The default is 16: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn max_sessions(mut self, max_sessions: usize) -> Self {
        self.max_sessions = max_sessions;
        self
    }

    /// Sets how many failed answers to a challenge a Host takes from a Client before it refuses
    /// the Invitation (M2-124 section 6.7). Only [`host`](Self::host) uses it. Zero is refused
    /// where the link is made.
    ///
    /// The default is 5: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn max_auth_failures(mut self, failures: u8) -> Self {
        self.max_auth_failures = failures;
        self
    }

    /// Sets how long a Host delays its answer to a Client's first failed answer to a challenge;
    /// each later failure doubles it (M2-124 section 6.7). Only [`host`](Self::host) uses it.
    ///
    /// The default is 100 ms, the figure M2-124 section 6.7 suggests.
    #[must_use]
    pub fn auth_failure_delay(mut self, delay: Duration) -> Self {
        self.auth_failure_delay = delay;
        self
    }

    /// Sets the longest the link's thread waits for a UDP packet in one read. It is also how late
    /// the thread notices a deadline or a close if the UDP packet that wakes it is lost.
    ///
    /// The default is 100 ms: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn longest_wait(mut self, wait: Duration) -> Self {
        self.waits.longest = wait;
        self
    }

    /// Sets the shortest the link's thread waits for a UDP packet in one read, so a timer that is
    /// due again at once does not make it spin. It must not be zero: the socket refuses a
    /// zero read timeout, and [`connect`](Self::connect) and [`host`](Self::host) return
    /// [`Error::InvalidInput`].
    ///
    /// The default is 1 ms: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn shortest_wait(mut self, wait: Duration) -> Self {
        self.waits.shortest = wait;
        self
    }

    /// Sets how many UMP packets [`send_at`](NetworkLink::send_at) schedules at once;
    /// a call that would pass it is refused whole with [`TrySendError::Full`](std::sync::mpsc::TrySendError::Full),
    /// which returns its packets. Zero refuses every `send_at`.
    ///
    /// The default is 1024: this crate's choice; M2-124 gives no figure.
    #[must_use]
    pub fn scheduled_capacity(mut self, packets: usize) -> Self {
        self.scheduled_capacity = packets;
        self
    }

    /// Sets a hook the link's thread calls, with no payload, after a UDP packet arrived or a
    /// timer fired, which is when an event may have been queued; and when the thread ends on an
    /// error ([`error`](NetworkLink::error)). It is not called for an event the application's own
    /// call raised (for example the `Closed` that [`close_session`](NetworkLink::close_session)
    /// queues): the caller of that method knows, and reads it with `next_event`. It tells the application to call
    /// [`next_event`](NetworkLink::next_event) until it returns `None`; some calls find nothing,
    /// as not every UDP packet raises an event.
    ///
    /// The hook runs on the link's thread, without the link's lock, so it may call the link. It
    /// must not block: the thread reads the socket and runs the Session timers, and a hook that
    /// waits delays both. Wake a thread, signal a channel or set a flag in it.
    ///
    /// By default there is no hook and the application polls.
    #[must_use]
    pub fn notify(mut self, notify: impl Fn() + Send + Sync + 'static) -> Self {
        self.notify = Some(Notify(Arc::new(notify)));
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
    /// `host_addr` is anything [`UdpSocket::connect`] takes, such as `"192.168.1.20:5673"` or
    /// `("studio.local", 5673)`. A name is resolved here and the first address it yields is
    /// the Host's. Unless [`socket`](Self::socket) gave one, the link binds a UDP socket to an
    /// ephemeral port of that address's family. It counts time from its own origin, which it
    /// takes here. The link starts its thread here.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidInput`] if a figure is out of its range (the message names the setting
    /// and the range, and the source is the type's own error), if the shortest wait is zero, or
    /// if `host_addr` yields no address; otherwise [`Error::Socket`] for resolving the name,
    /// binding the socket or sending the Invitation, and [`Error::Thread`] if the thread cannot
    /// start.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_network_midi::EndpointIdentity;
    /// use tutti_network_midi_udp::Builder;
    ///
    /// let link = Builder::new()
    ///     .fec(Some(2))
    ///     .connect("studio.local:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
    /// # drop(link);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn connect(
        self,
        host_addr: impl ToSocketAddrs,
        identity: EndpointIdentity,
    ) -> Result<NetworkLink<Client>, Error> {
        let session = self.session()?;
        let events = self.events()?;
        let credentials = self.credentials()?;
        self.check()?;
        let figures = self.figures();
        let host_addr = host_addr
            .to_socket_addrs()
            .map_err(Error::socket)?
            .next()
            .ok_or_else(|| no_address("host_addr"))?;
        let socket = match self.socket {
            Some(socket) => socket,
            None => UdpSocket::bind(SocketAddr::new(unspecified_of(host_addr), 0))
                .map_err(Error::socket)?,
        };
        let clock = Clock::new();
        let client = Client::new(
            identity,
            credentials,
            session,
            host_addr,
            events,
            clock.now(),
        );
        let link = NetworkLink::over(socket, clock, client, figures);
        link.with(|client, now| client.connect(now))?;
        link.start()
    }

    /// Makes a Host link that listens on `bind_addr` as `identity`, with CryptoNonces from the
    /// operating system ([`OsNonceSource`]).
    ///
    /// `bind_addr` is anything [`UdpSocket::bind`] takes, such as `"0.0.0.0:5673"`: the link
    /// binds the first address it yields that binds. Unless [`socket`](Self::socket) gave one,
    /// the link binds a UDP socket to it; a given socket is used as it is and `bind_addr` is
    /// ignored. It counts time from its own origin, which it takes here. The link starts its thread
    /// here.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidInput`] if a figure is out of its range (the message names the setting
    /// and the range, and the source is the type's own error), if the shortest wait is zero, or
    /// if `bind_addr` yields no address; otherwise [`Error::Socket`] for resolving or binding,
    /// and [`Error::Thread`] if the thread cannot start.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_network_midi::EndpointIdentity;
    /// use tutti_network_midi_udp::Builder;
    ///
    /// let host = Builder::new()
    ///     .admit_all()
    ///     .host("0.0.0.0:5673", EndpointIdentity::new("Studio", "HOST-1")?)?;
    /// # drop(host);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn host(
        self,
        bind_addr: impl ToSocketAddrs,
        identity: EndpointIdentity,
    ) -> Result<NetworkLink<Host>, Error> {
        let session = self.session()?;
        let events = self.events()?;
        let max_sessions = non_zero("max_sessions", self.max_sessions)?;
        let auth_throttle = AuthThrottle::new(
            non_zero("max_auth_failures", self.max_auth_failures)?,
            checked::<AuthFailureDelay>("auth_failure_delay", self.auth_failure_delay)?,
        );
        let admission = self.admission()?;
        self.check()?;
        let figures = self.figures();
        let socket = match self.socket {
            Some(socket) => socket,
            None => {
                let addrs: Vec<SocketAddr> = bind_addr
                    .to_socket_addrs()
                    .map_err(Error::socket)?
                    .collect();
                if addrs.is_empty() {
                    return Err(no_address("bind_addr"));
                }
                UdpSocket::bind(&addrs[..]).map_err(Error::socket)?
            }
        };
        let config = HostConfig::new(
            identity,
            admission,
            max_sessions,
            events,
            session,
            auth_throttle,
        );
        let host = Host::new(config, OsNonceSource);
        NetworkLink::over(socket, Clock::new(), host, figures).start()
    }

    /// The session figures, each checked against its type's range.
    pub(super) fn session(&self) -> Result<SessionConfig, Error> {
        Ok(SessionConfig::new(
            checked::<PingInterval>("ping_interval", self.ping_interval)?,
            checked::<PingTimeout>("ping_timeout", self.ping_timeout)?,
            checked::<RepeatTimeout>("repeat_timeout", self.repeat_timeout)?,
            checked::<PendingTimeout>("pending_timeout", self.pending_timeout)?,
            checked::<IdleIntervalLimit>("idle_interval_limit", self.idle_interval_limit)?,
            non_zero("out_of_order_window", self.out_of_order_window)?,
            non_zero("outstanding_pings", self.outstanding_pings)?,
        )
        .fec(
            self.fec
                .map(|repeats| checked::<Fec>("fec", repeats))
                .transpose()?,
        )
        .retransmit_buffer(
            self.retransmit_buffer
                .map(|commands| checked::<RetransmitBuffer>("retransmit_buffer", commands))
                .transpose()?,
        )
        .retransmit_request_limit(
            self.retransmit_request_limit
                .map(|requests| {
                    checked::<RetransmitRequestLimit>("retransmit_request_limit", requests)
                })
                .transpose()?,
        )
        .idle_interval(checked::<IdleInterval>(
            "idle_interval",
            self.idle_interval,
        )?)
        .retransmit_request_delay(checked::<RetransmitRequestDelay>(
            "retransmit_request_delay",
            self.retransmit_request_delay,
        )?)
        .repeat_delay(checked::<RepeatDelay>("repeat_delay", self.repeat_delay)?))
    }

    fn events(&self) -> Result<EventCapacity, Error> {
        checked("event_capacity", self.event_capacity)
    }

    /// The Client's secrets, the username checked.
    fn credentials(&self) -> Result<Credentials, Error> {
        let mut credentials = Credentials::default();
        if let Some(secret) = &self.secret {
            credentials = credentials.secret(secret.as_str());
        }
        if let Some((name, password)) = &self.user {
            credentials = credentials.user(username("user", name)?, password.as_str());
        }
        Ok(credentials)
    }

    /// The Host's admission, each username checked.
    fn admission(&self) -> Result<Admission, Error> {
        Ok(match &self.admit {
            Admit::Invitation => Admission::Invitation,
            Admit::All => Admission::Open,
            Admit::SharedSecret(secret) => Admission::SharedSecret(secret.as_str().into()),
            Admit::Users(users) => Admission::Users(
                users
                    .iter()
                    .map(|(name, password)| Ok((username("users", name)?, password.clone())))
                    .collect::<Result<Vec<_>, Error>>()?
                    .into(),
            ),
        })
    }

    /// The figures the link takes besides its endpoint and socket.
    fn figures(&self) -> Figures {
        Figures {
            waits: self.waits,
            scheduled_capacity: self.scheduled_capacity,
            event_capacity: self.event_capacity,
            notify: self.notify.clone(),
        }
    }

    /// Refuses figures the thread cannot run with.
    fn check(&self) -> Result<(), Error> {
        if self.waits.shortest.is_zero() {
            return Err(Error::invalid(
                "shortest_wait",
                "the socket refuses a zero read timeout, so it must not be zero",
            ));
        }
        Ok(())
    }
}

/// What std answers when a name resolves to no address.
fn no_address(setting: &'static str) -> Error {
    Error::invalid(setting, "could not resolve to any addresses")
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
