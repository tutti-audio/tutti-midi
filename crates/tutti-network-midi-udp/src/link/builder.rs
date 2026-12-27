//! [`Builder`]: the settings a link needs before it exists.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::time::Duration;
use tutti_network_midi::{Client, EndpointIdentity, Host, HostConfig};

#[cfg(doc)]
use tutti_network_midi::SessionConfig;

mod authentication;
mod session;

use super::state::{Settings, Waits};
use super::{NetworkLink, Notify};
use crate::{Error, OsNonceSource};
use authentication::Admit;
use session::non_zero;
use tutti_midi_time::Clock;
use tutti_network_midi::authentication::Secret;

const fn millis(count: u64) -> Duration {
    Duration::from_millis(count)
}

/// The settings of a [`NetworkLink`], and the calls that make one.
///
/// [`NetworkLink::connect`] and [`NetworkLink::host`] use the defaults. Use a builder when a link
/// needs something else: call [`new`](Self::new), one method per setting, then
/// [`connect`](Self::connect) or [`host`](Self::host), as with [`std::thread::Builder`].
///
/// # Examples
///
/// A Client that repeats data, for a network that loses packets:
///
/// ```no_run
/// use std::time::Duration;
/// use tutti_network_midi_udp::Builder;
/// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
///
/// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
/// let link = Builder::new()
///     // Send each packet of data again with the next two.
///     .fec(Some(2))
///     // Keep 512 sent commands, to resend what the other side asks for.
///     .retransmit_buffer(Some(512))
///     .retransmit_request_limit(Some(5))
///     .max_wait(Duration::from_millis(50))
///     .connect("192.168.1.20:5673", identity)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// A Host with a password, and a Client that knows it:
///
/// ```no_run
/// use tutti_network_midi_udp::Builder;
/// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
///
/// let host = Builder::new()
///     .shared_secret("1234")
///     .host("0.0.0.0:5673", EndpointIdentity::new("Studio", "HOST-1")?)?;
/// let client = Builder::new()
///     .secret("1234")
///     .connect("192.168.1.20:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Defaults and checks
///
/// Where the standard M2-124 gives a value or a recommendation, it is the default, and the method
/// cites it. Otherwise the method says "M2-124 does not specify a value."
///
/// Recovering lost data (forward error correction, retransmission and Retransmit Requests) is off
/// by default, as in [`SessionConfig::new`]. Turn it on for a network that loses UDP packets.
///
/// Nothing is checked until [`connect`](Self::connect) or [`host`](Self::host). A value out of
/// range then gives [`Error::InvalidInput`], naming the setting and the range, with the type's own
/// error as its [`source`](std::error::Error::source). A username that is empty, contains a NUL or
/// a leading Byte Order Mark, or is longer than 988 bytes is refused the same way.
///
/// # Settings of one role
///
/// A setting that does not apply to the role is ignored:
///
/// - For [`connect`](Self::connect) only: [`secret`](Self::secret), [`user`](Self::user).
/// - For [`host`](Self::host) only: [`admit_all`](Self::admit_all),
///   [`shared_secret`](Self::shared_secret), [`users`](Self::users),
///   [`max_sessions`](Self::max_sessions), [`max_auth_failures`](Self::max_auth_failures),
///   [`auth_failure_delay`](Self::auth_failure_delay),
///   [`max_auth_failure_delay`](Self::max_auth_failure_delay),
///   [`auth_failure_lifetime`](Self::auth_failure_lifetime),
///   [`tracked_auth_peers`](Self::tracked_auth_peers).
///
/// `Builder` is `Send` and `Sync`.
#[derive(Debug)]
pub struct Builder {
    /// Each setting that is `None` keeps the protocol crate's default.
    ping_interval: Option<Duration>,
    ping_timeout: Option<Duration>,
    repeat_delay: Option<Duration>,
    repeat_timeout: Option<Duration>,
    pending_timeout: Option<Duration>,
    idle_interval: Option<Duration>,
    idle_interval_limit: Option<Duration>,
    retransmit_request_delay: Option<Duration>,
    out_of_order_window: Option<u16>,
    outstanding_pings: Option<usize>,
    /// The outer `None` is unset; an inner `None` turns the mechanism off.
    fec: Option<Option<u8>>,
    retransmit_buffer: Option<Option<usize>>,
    retransmit_request_limit: Option<Option<u8>>,
    event_capacity: Option<usize>,
    secret: Option<Secret>,
    user: Option<(String, Secret)>,
    admit: Admit,
    max_sessions: Option<usize>,
    max_auth_failures: Option<u8>,
    auth_failure_delay: Option<Duration>,
    /// `None` leaves `AuthThrottle`'s own.
    max_auth_failure_delay: Option<Duration>,
    auth_failure_lifetime: Option<Duration>,
    tracked_auth_peers: Option<u16>,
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
    /// Creates a builder with every setting at its default; each method below states its own.
    #[must_use]
    pub fn new() -> Self {
        Self {
            ping_interval: None,
            ping_timeout: None,
            repeat_delay: None,
            repeat_timeout: None,
            pending_timeout: None,
            idle_interval: None,
            idle_interval_limit: None,
            retransmit_request_delay: None,
            out_of_order_window: None,
            outstanding_pings: None,
            fec: None,
            retransmit_buffer: None,
            retransmit_request_limit: None,
            event_capacity: None,
            secret: None,
            user: None,
            admit: Admit::Invitation,
            max_sessions: None,
            max_auth_failures: None,
            auth_failure_delay: None,
            max_auth_failure_delay: None,
            auth_failure_lifetime: None,
            tracked_auth_peers: None,
            waits: Waits {
                max: millis(100),
                min: millis(1),
            },
            scheduled_capacity: 1024,
            notify: None,
            socket: None,
        }
    }

    /// Sets the longest the link's thread waits for a packet in one read.
    ///
    /// It is also how late the thread may notice a deadline or a close, if the packet that wakes it
    /// is lost. The default is 100 ms: M2-124 does not specify a value.
    ///
    /// # Examples
    ///
    /// See the [type's examples](Self#examples).
    #[must_use]
    pub fn max_wait(mut self, wait: Duration) -> Self {
        self.waits.max = wait;
        self
    }

    /// Sets the shortest the link's thread waits for a packet in one read.
    ///
    /// It keeps a timer that is due again at once from making the thread spin. The default is 1 ms:
    /// M2-124 does not specify a value.
    ///
    /// # Errors
    ///
    /// [`connect`](Self::connect) and [`host`](Self::host) return [`Error::InvalidInput`] if it is
    /// zero, because a socket refuses a zero read timeout.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().min_wait(Duration::ZERO).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "min_wait", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn min_wait(mut self, wait: Duration) -> Self {
        self.waits.min = wait;
        self
    }

    /// Sets how many packets [`send_at`](NetworkLink::send_at) keeps waiting at once.
    ///
    /// A call that would pass it is refused whole with
    /// [`TrySendError::Full`](std::sync::mpsc::TrySendError::Full), which returns its packets. Zero
    /// refuses every `send_at`. The default is 1024: M2-124 does not specify a value.
    ///
    /// # Examples
    ///
    /// Room for more scheduled packets than the default:
    ///
    /// ```no_run
    /// use tutti_network_midi_udp::Builder;
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let link = Builder::new()
    ///     .scheduled_capacity(8192)
    ///     .connect("192.168.1.20:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn scheduled_capacity(mut self, packets: usize) -> Self {
        self.scheduled_capacity = packets;
        self
    }

    /// Sets a function to call when an event may be waiting.
    ///
    /// Call [`next_event`](NetworkLink::next_event) until it returns `None`; a call may find
    /// nothing, because not every packet produces an event. It is called after a packet arrives or
    /// a timer fires, and when the thread ends on an error ([`error`](NetworkLink::error)). It is
    /// not called for events your own call produced, such as the `Closed` of
    /// [`close_session`](NetworkLink::close_session).
    ///
    /// The function runs on the link's thread and may call the link. It must not block, because the
    /// thread also reads the socket and runs the timers: signal a channel or set a flag. By default
    /// there is none, and you poll.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::sync::mpsc;
    /// use tutti_network_midi_udp::Builder;
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let (wake, woken) = mpsc::sync_channel(1);
    /// let link = Builder::new()
    ///     .notify(move || {
    ///         let _ = wake.try_send(());
    ///     })
    ///     .connect("192.168.1.20:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
    /// woken.recv()?;
    /// while let Some(arrival) = link.next_event() {
    ///     println!("{:?}", arrival.event);
    /// }
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn notify(mut self, notify: impl Fn() + Send + Sync + 'static) -> Self {
        self.notify = Some(Notify(Arc::new(notify)));
        self
    }

    /// Makes the link use a socket you bound, instead of binding one.
    ///
    /// Its address is the one the peer sees. For [`host`](Self::host), the `bind_addr` given there
    /// is then ignored, and this is the port the Host listens on and sends from (M2-124 section
    /// 3.2).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::net::UdpSocket;
    /// use tutti_network_midi_udp::Builder;
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let socket = UdpSocket::bind("0.0.0.0:5004")?;
    /// let link = Builder::new()
    ///     .socket(socket)
    ///     .connect("192.168.1.20:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn socket(mut self, socket: UdpSocket) -> Self {
        self.socket = Some(socket);
        self
    }

    /// Makes a Client that invites the Host at `host_addr`, introducing itself as `identity`.
    ///
    /// `host_addr` is anything [`UdpSocket::connect`] takes, such as `"192.168.1.20:5673"` or
    /// `("studio.local", 5673)`. A name is resolved here, and the first address it gives is used.
    ///
    /// Unless [`socket`](Self::socket) gave one, the link binds a free UDP port of that address's
    /// family. It starts counting time, and its thread, here.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidInput`] if a setting is out of range, the least wait is zero, or
    ///   `host_addr` gives no address.
    /// - [`Error::Socket`] if resolving, binding or sending the Invitation fails.
    /// - [`Error::Thread`] if the thread cannot start.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_network_midi_udp::Builder;
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let link = Builder::new()
    ///     .fec(Some(2))
    ///     .connect("studio.local:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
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
        let settings = self.settings();
        let host_addr = host_addr
            .to_socket_addrs()
            .map_err(Error::socket)?
            .next()
            .ok_or_else(|| no_address("host_addr"))?;
        let socket = match self.socket {
            Some(socket) => socket,
            None => UdpSocket::bind(SocketAddr::new(unspecified_ip_for(host_addr), 0))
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
        let link = NetworkLink::with_socket(socket, clock, client, settings);
        link.with_endpoint(|client, now| client.connect(now))?;
        link.start()
    }

    /// Makes a Host that listens on `bind_addr`, introducing itself as `identity`.
    ///
    /// `bind_addr` is anything [`UdpSocket::bind`] takes, such as `"0.0.0.0:5673"`; the first
    /// address that can be bound is used. A socket given with [`socket`](Self::socket) is used as
    /// it is, and `bind_addr` is ignored.
    ///
    /// The random values of password checks come from the operating system ([`OsNonceSource`]). The
    /// link starts counting time, and its thread, here.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidInput`] if a setting is out of range, the least wait is zero, or
    ///   `bind_addr` gives no address.
    /// - [`Error::Socket`] if resolving or binding fails.
    /// - [`Error::Thread`] if the thread cannot start.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_network_midi_udp::Builder;
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let host = Builder::new()
    ///     .admit_all()
    ///     .host("0.0.0.0:5673", EndpointIdentity::new("Studio", "HOST-1")?)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn host(
        self,
        bind_addr: impl ToSocketAddrs,
        identity: EndpointIdentity,
    ) -> Result<NetworkLink<Host>, Error> {
        let session = self.session()?;
        let events = self.events()?;
        let max_sessions = self
            .max_sessions
            .map(|max| non_zero("max_sessions", max))
            .transpose()?;
        let auth_throttle = self.auth_throttle()?;
        let admission = self.admission()?;
        self.check()?;
        let settings = self.settings();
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
        let mut config = HostConfig::new(identity, admission)
            .event_capacity(events)
            .session(session)
            .auth_throttle(auth_throttle);
        if let Some(max) = max_sessions {
            config = config.max_sessions(max);
        }
        let host = Host::new(config, OsNonceSource);
        NetworkLink::with_socket(socket, Clock::new(), host, settings).start()
    }

    /// The settings the link takes besides its endpoint and socket.
    fn settings(&self) -> Settings {
        Settings {
            waits: self.waits,
            scheduled_capacity: self.scheduled_capacity,
            notify: self.notify.clone(),
        }
    }

    /// Refuses settings the thread cannot run with.
    fn check(&self) -> Result<(), Error> {
        if self.waits.min.is_zero() {
            return Err(Error::invalid(
                "min_wait",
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
const fn unspecified_ip_for(addr: SocketAddr) -> IpAddr {
    match addr {
        SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    }
}

#[cfg(test)]
mod tests;
