//! [`Builder`]: the settings a link needs before it exists.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::time::Duration;
use tutti_network_midi::config::{
    AuthFailureDelay, AuthThrottle, RepeatDelay, RetransmitRequestDelay,
};
use tutti_network_midi::ump_data::IdleInterval;
use tutti_network_midi::{Client, EndpointIdentity, Host, HostConfig};

#[cfg(doc)]
use tutti_network_midi::SessionConfig;

mod authentication;
mod session;

use super::state::{Settings, Waits};
use super::{NetworkLink, Notify};
use crate::{Error, OsNonceSource};
use authentication::{Admit, Secret};
use session::{checked, non_zero};
use tutti_midi_time::Clock;

const fn millis(count: u64) -> Duration {
    Duration::from_millis(count)
}

/// Chooses the settings of a [`NetworkLink`] before it exists, then makes it with
/// [`connect`](Self::connect) or [`host`](Self::host).
///
/// [`NetworkLink::connect`] and [`NetworkLink::host`] use the defaults below. A builder is for a
/// link whose settings differ, in the shape of [`std::thread::Builder`] and
/// [`OpenOptions`](std::fs::OpenOptions): [`new`](Self::new), one chained method per setting, then
/// the finishing call.
///
/// Where M2-124 gives a setting or a recommendation the default is that setting, and the method
/// cites it. Where it gives none, the method says "M2-124 does not specify a value."
/// Forward error correction, retransmission and Retransmit Requests are off by default, as in
/// [`SessionConfig::new`]: turn them on for a network that loses UDP packets, and off again with
/// `None`.
///
/// Durations are [`Duration`]s and counts are integers. Nothing is checked until
/// [`connect`](Self::connect) or [`host`](Self::host): a value outside the range its method names
/// makes them return an [`Error::InvalidInput`] whose message names the setting and the range, and
/// whose [`source`](std::error::Error::source) is the type's own error. A secret, a username and a
/// password are given as `&str`; a username that is empty, contains a NUL or a leading Byte Order
/// Mark, or is longer than 988 bytes is refused the same way.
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
///     .max_wait(Duration::from_millis(50))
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
    secret: Option<Secret>,
    user: Option<(String, Secret)>,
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
    /// Creates a builder with every setting at its default; each method below states its own.
    #[must_use]
    pub fn new() -> Self {
        Self {
            ping_interval: millis(2_000),
            ping_timeout: millis(6_000),
            repeat_delay: RepeatDelay::MIN_RECOMMENDED.get(),
            repeat_timeout: millis(5_000),
            pending_timeout: millis(60_000),
            idle_interval: IdleInterval::MAX.get(),
            idle_interval_limit: millis(2_000),
            retransmit_request_delay: RetransmitRequestDelay::EXAMPLE.get(),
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
            auth_failure_delay: AuthFailureDelay::EXAMPLE.get(),
            waits: Waits {
                max: millis(100),
                min: millis(1),
            },
            scheduled_capacity: 1024,
            notify: None,
            socket: None,
        }
    }

    /// Sets the most the link's thread waits for a UDP packet in one read. It is also how late
    /// the thread notices a deadline or a close if the UDP packet that wakes it is lost.
    ///
    /// The default is 100 ms: M2-124 does not specify a value.
    #[must_use]
    pub fn max_wait(mut self, wait: Duration) -> Self {
        self.waits.max = wait;
        self
    }

    /// Sets the least the link's thread waits for a UDP packet in one read, so a timer that is
    /// due again at once does not make it spin. It must not be zero: the socket refuses a
    /// zero read timeout, and [`connect`](Self::connect) and [`host`](Self::host) return
    /// [`Error::InvalidInput`].
    ///
    /// The default is 1 ms: M2-124 does not specify a value.
    #[must_use]
    pub fn min_wait(mut self, wait: Duration) -> Self {
        self.waits.min = wait;
        self
    }

    /// Sets how many UMP packets [`send_at`](NetworkLink::send_at) schedules at once;
    /// a call that would pass it is refused whole with [`TrySendError::Full`](std::sync::mpsc::TrySendError::Full),
    /// which returns its packets. Zero refuses every `send_at`.
    ///
    /// The default is 1024: M2-124 does not specify a value.
    #[must_use]
    pub fn scheduled_capacity(mut self, packets: usize) -> Self {
        self.scheduled_capacity = packets;
        self
    }

    /// Sets a function the link's thread calls when an event may be waiting: after a UDP packet
    /// arrived or a timer fired, and when the thread ends on an error
    /// ([`error`](NetworkLink::error)). Respond by calling
    /// [`next_event`](NetworkLink::next_event) until it returns `None`; a call may find nothing,
    /// because not every UDP packet produces an event. It is not called for an event your own call
    /// produced (for example the `Closed` that [`close_session`](NetworkLink::close_session)
    /// queues): the caller knows, and reads it with `next_event`.
    ///
    /// The hook runs on the link's thread, without the link's lock, so it may call the link. It
    /// must not block: the thread reads the socket and runs the Session timers, and a hook that
    /// waits delays both. Wake a thread, signal a channel or set a flag in it.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::sync::mpsc;
    /// use tutti_network_midi::EndpointIdentity;
    /// use tutti_network_midi_udp::Builder;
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
    /// [`Error::InvalidInput`] if a setting is out of its range (the message names the setting
    /// and the range, and the source is the type's own error), if the least wait is zero, or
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
    /// [`Error::InvalidInput`] if a setting is out of its range (the message names the setting
    /// and the range, and the source is the type's own error), if the least wait is zero, or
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
        let config = HostConfig::new(
            identity,
            admission,
            max_sessions,
            events,
            session,
            auth_throttle,
        );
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
