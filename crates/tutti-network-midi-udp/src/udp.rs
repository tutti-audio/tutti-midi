//! [`NetworkLink`]: a Client or Host running over a `std::net::UdpSocket`, fed by a
//! [`LinkLoop`] the application runs on a thread of its choice.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, MutexGuard};
use std::time::Duration;
use tutti_rt_lock::Mutex;
use tutti_ump::Instant;
use tutti_units::Losses;

use crate::{Error, Role};
use tutti_network_midi::{Client, EndpointIdentity, Event, Host, Transmit, bye};
use tutti_ump::Ump;

mod builder;

pub use builder::Builder;

/// The size past which a UDP packet should not go (M2-124 section 5.1.1).
const MAX_UDP_PACKET_BYTES: usize = 1400;

/// The link's clock: the OS clock read through `web_time`, and the one place its instants become
/// the endpoint's [`Instant`]s and back. An endpoint's instant is the microseconds since `origin`,
/// taken when the link is made, so every instant the link hands out shares that one origin.
#[derive(Clone, Copy, Debug)]
struct Clock {
    origin: web_time::Instant,
}

impl Clock {
    fn new() -> Self {
        Self {
            origin: web_time::Instant::now(),
        }
    }

    /// The link's current instant; microseconds past `u64::MAX` saturate.
    fn now(self) -> Instant {
        let micros = web_time::Instant::now()
            .saturating_duration_since(self.origin)
            .as_micros();
        Instant::from_micros(u64::try_from(micros).unwrap_or(u64::MAX))
    }

    /// The OS instant of an endpoint's `deadline`, or `None` where it is past what the OS clock
    /// holds.
    fn to_os(self, deadline: Instant) -> Option<web_time::Instant> {
        self.origin
            .checked_add(Duration::from_micros(deadline.as_micros()))
    }
}

/// What the lock guards: the endpoint, the count of UDP packets the OS refused, and whether the
/// link was closed.
struct Locked<E> {
    endpoint: E,
    /// UDP packets dropped because the OS refused them for their destination.
    refused: Losses,
    /// Set by `close`: the loop returns once the endpoint holds no Session.
    closed: bool,
}

/// The longest and shortest the loop waits for a UDP packet in one read.
#[derive(Clone, Copy, Debug)]
struct Waits {
    longest: Duration,
    shortest: Duration,
}

impl<E: Role> Locked<E> {
    /// Sends every UDP packet the endpoint has queued, in the order it queued them, through `send`.
    /// A UDP packet the OS refuses for its own destination is dropped and counted
    /// ([`is_per_destination`]); the rest still go.
    ///
    /// # Errors
    ///
    /// The first error that is the socket's, not a destination's. The UDP packets after it are
    /// discarded.
    fn send_all(&mut self, mut send: impl FnMut(&Transmit) -> io::Result<()>) -> io::Result<()> {
        let mut sent = Ok(());
        while let Some(transmit) = self.endpoint.next_transmit() {
            if sent.is_err() {
                continue;
            }
            match send(&transmit) {
                Ok(()) => {}
                Err(e) if is_per_destination(e.kind()) => self.refused += Losses::lost(1),
                Err(e) => sent = Err(e),
            }
        }
        sent
    }
}

/// Whether a send error is its destination's rather than the socket's: the peer's host or
/// network cannot be reached, the network is down for now, its port refuses, or its address
/// cannot be used. UDP drops such a UDP packet and the link carries on; any other kind (a
/// permission, a closed descriptor, a buffer) is the socket's.
const fn is_per_destination(kind: io::ErrorKind) -> bool {
    matches!(
        kind,
        io::ErrorKind::HostUnreachable
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::NetworkDown
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::AddrNotAvailable
    )
}

/// Whether the loop, which waits for the deadline it read before a call, must read it again:
/// the call set a deadline that falls due before the one it waits for. A deadline where there
/// was none is earlier.
fn moved_earlier(before: Option<Instant>, after: Option<Instant>) -> bool {
    match (before, after) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(before), Some(after)) => after < before,
    }
}

/// What the link and its loop share.
struct Shared<E> {
    socket: UdpSocket,
    clock: Clock,
    waits: Waits,
    locked: Mutex<Locked<E>>,
}

impl<E> Shared<E> {
    /// The guard of the lock; `tutti_rt_lock` answers it whether or not a panicking holder
    /// poisoned it, and every holder leaves the endpoint consistent where it can panic (the
    /// endpoint's own calls).
    fn lock(&self) -> MutexGuard<'_, Locked<E>> {
        self.locked.lock()
    }

    /// Ends a blocking read of the loop by sending a zero-length UDP packet from the socket to
    /// itself: where the socket is bound to an unspecified address it is sent to loopback, which
    /// the socket receives on. The loop recognises it by its length and source port and does not
    /// pass it to the endpoint. A UDP packet that cannot be sent is not an error: the loop reads
    /// the clock again within its longest wait anyway.
    fn wake_loop(&self) {
        if let Ok(mut local) = self.socket.local_addr() {
            match local.ip() {
                IpAddr::V4(ip) if ip.is_unspecified() => {
                    local.set_ip(IpAddr::V4(Ipv4Addr::LOCALHOST));
                }
                IpAddr::V6(ip) if ip.is_unspecified() => {
                    local.set_ip(IpAddr::V6(Ipv6Addr::LOCALHOST));
                }
                _ => {}
            }
            let _ = self.socket.send_to(&[], local);
        }
    }
}

/// One end of a Network MIDI 2.0 connection over a UDP socket.
///
/// [`NetworkLink::connect`] makes a Client and [`NetworkLink::host`] a Host, each with the
/// defaults of a [`Builder`]; use the builder to choose a figure before the link exists. Each
/// returns two values:
///
/// - the link, which you use to send MIDI ([`send`](NetworkLink::send)), to end Sessions
///   ([`close`](Self::close)), to read what happens ([`next_event`](Self::next_event): Sessions
///   opening and closing, and MIDI arriving) and to read error and loss counters;
/// - a [`LinkLoop`], which reads the socket. Nothing is received until you call
///   [`LinkLoop::run`], which blocks, so run it on its own thread.
///
/// If events arrive faster than you read them, the excess is discarded and counted in
/// [`losses`](Self::losses).
///
/// Dropping the link closes it, as [`close`](Self::close) does.
///
/// # Examples
///
/// See the [crate root](crate) for a Client and a Host.
pub struct NetworkLink<E: Role + Send + 'static> {
    shared: Arc<Shared<E>>,
}

impl<E: Role + Send + 'static> core::fmt::Debug for NetworkLink<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NetworkLink")
            .field("local_addr", &self.shared.socket.local_addr())
            .finish_non_exhaustive()
    }
}

impl NetworkLink<Client> {
    /// Creates a Client link that invites the Host at `host_addr` as `identity`, and sends the
    /// Invitation. `host_addr` is anything [`UdpSocket::connect`] takes, such as
    /// `"192.168.1.20:5673"`; the first address it resolves to is the Host's.
    ///
    /// The link binds a UDP socket to an ephemeral port of the address family of `host_addr`,
    /// which is the address the Host sees. It counts time from its own origin, which it takes
    /// here. Every other figure is the default of a [`Builder`]; use [`Builder::connect`] to
    /// choose one.
    ///
    /// Returns the link and the [`LinkLoop`] to run on a thread. The Host's answer is read only
    /// while the loop runs.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](io::ErrorKind::InvalidInput) if `host_addr` yields no address; otherwise
    /// the error from resolving it, binding the socket or sending the Invitation.
    pub fn connect(
        host_addr: impl ToSocketAddrs,
        identity: EndpointIdentity,
    ) -> io::Result<(Self, LinkLoop<Client>)> {
        Builder::new().connect(host_addr, identity)
    }

    /// Sends `packets` to the Host.
    ///
    /// # Errors
    ///
    /// [`Error::Endpoint`] if no Session is Established, and [`Error::Socket`] if the socket
    /// failed to send. When both happen the socket's error is returned.
    pub fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        self.with(|client, now| client.send(now, packets))
            .map_err(Error::Socket)?
            .map_err(Error::Endpoint)
    }
}

impl NetworkLink<Host> {
    /// Creates a Host link that listens on `bind_addr` as `identity`. `bind_addr` is anything
    /// [`UdpSocket::bind`] takes, such as `"0.0.0.0:5673"`; the first address it yields that
    /// binds is the Host's.
    ///
    /// Every Invitation is reported as an [`Event::Invitation`] that waits for the application:
    /// answer it with [`accept`](Self::accept) or [`reject`](Self::reject). A Host that
    /// admits every Client, or checks a password, is a [`Builder`] with
    /// [`admit_all`](Builder::admit_all), [`shared_secret`](Builder::shared_secret) or
    /// [`users`](Builder::users); this default leaves each decision to the application.
    /// The nonces of authentication come from the operating system ([`OsNonceSource`]). Every
    /// other figure is the default of a [`Builder`]; use [`Builder::host`] to choose one.
    ///
    /// Returns the link and the [`LinkLoop`] to run on a thread. UDP packets are received only
    /// while the loop runs.
    ///
    /// [`OsNonceSource`]: crate::OsNonceSource
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](io::ErrorKind::InvalidInput) if `bind_addr` yields no address; otherwise
    /// the error from binding the socket.
    pub fn host(
        bind_addr: impl ToSocketAddrs,
        identity: EndpointIdentity,
    ) -> io::Result<(Self, LinkLoop<Host>)> {
        Builder::new().host(bind_addr, identity)
    }

    /// Sends `packets` to the Client at `peer`.
    ///
    /// # Errors
    ///
    /// [`Error::Endpoint`] if no Session is Established with `peer`, and [`Error::Socket`] if
    /// the socket failed to send. When both happen the socket's error is returned.
    pub fn send(&self, peer: SocketAddr, packets: &[Ump]) -> Result<(), Error> {
        self.with(|host, now| host.send(now, peer, packets))
            .map_err(Error::Socket)?
            .map_err(Error::Endpoint)
    }

    /// Accepts the Invitation of the Client at `peer`, which was reported as an
    /// [`Event::Invitation`]. Nothing happens if there is no such Invitation.
    ///
    /// # Errors
    ///
    /// The error from the socket.
    pub fn accept(&self, peer: SocketAddr) -> io::Result<()> {
        self.with(|host, now| host.accept(now, peer))
    }

    /// Declines the Invitation of the Client at `peer`, which was reported as an
    /// [`Event::Invitation`]. Nothing happens if there is no such Invitation.
    ///
    /// # Errors
    ///
    /// The error from the socket.
    pub fn reject(&self, peer: SocketAddr) -> io::Result<()> {
        self.with(|host, now| host.reject(now, peer))
    }

    /// Ends the Session with the Client at `peer` with a Bye whose reason is "User terminated
    /// session" (M2-124 section 6.16, Table 27). Nothing happens if there is no such Session.
    ///
    /// The Bye is repeated until the Client answers with a Bye Reply or the repeat timeout
    /// passes, while the [`LinkLoop`] runs.
    ///
    /// # Errors
    ///
    /// The error from the socket.
    pub fn close_session(&self, peer: SocketAddr) -> io::Result<()> {
        self.with(|host, now| host.close(now, peer, bye::Reason::UserTerminatedSession))
    }
}

impl<E: Role + Send + 'static> NetworkLink<E> {
    /// Creates a link over `socket`, which is the one source address the peer sees: a Host's
    /// listening port or a Client's own. `clock` is the link's origin.
    fn over(socket: UdpSocket, clock: Clock, endpoint: E, waits: Waits) -> (Self, LinkLoop<E>) {
        let shared = Arc::new(Shared {
            socket,
            clock,
            waits,
            locked: Mutex::new(Locked {
                endpoint,
                refused: Losses::ZERO,
                closed: false,
            }),
        });
        let link_loop = LinkLoop {
            shared: Arc::clone(&shared),
        };
        (Self { shared }, link_loop)
    }

    /// Returns the address the socket is bound to.
    ///
    /// # Errors
    ///
    /// The error from the socket.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.shared.socket.local_addr()
    }

    /// Calls `f` with the [`Client`] or [`Host`] and the current time, then sends the UDP packets
    /// the call produced, in order, before returning `f`'s result.
    ///
    /// Use it for what the other methods do not cover, for example
    /// `link.with(|client, now| client.session_reset(now))`. The loop is woken if the call set a
    /// timer that falls due earlier than the one it waits for.
    ///
    /// If the operating system refuses a UDP packet because its destination cannot be reached (host
    /// unreachable, port closed) the UDP packet is dropped, as UDP allows, and counted in
    /// [`refused_sends`](Self::refused_sends).
    ///
    /// # Errors
    ///
    /// Any other error of the socket. `f` has run, and the UDP packets after the one that failed
    /// are discarded.
    ///
    /// # Deadlocks
    ///
    /// `f` runs while the link's lock is held; calling another method of this link from inside
    /// `f` deadlocks.
    pub fn with<R>(&self, f: impl FnOnce(&mut E, Instant) -> R) -> io::Result<R> {
        let mut locked = self.shared.lock();
        let before = locked.endpoint.deadline();
        let result = f(&mut locked.endpoint, self.shared.clock.now());
        let sent = locked.send_all(|t| self.shared.socket.send_to(&t.udp_packet, t.to).map(drop));
        let earlier = moved_earlier(before, locked.endpoint.deadline());
        drop(locked);
        if earlier {
            self.shared.wake_loop();
        }
        sent.map(|()| result)
    }

    /// Removes and returns the next [`Event`] that has arrived, oldest first, or `None` if there
    /// is none. It never waits.
    pub fn next_event(&self) -> Option<Event> {
        self.shared.lock().endpoint.next_event()
    }

    /// Returns the current time as an [`Instant`] counted from this link's origin, the same clock
    /// [`with`](Self::with) gives its closure.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.shared.clock.now()
    }

    /// Returns how many events were discarded because the queue was full before you read them.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.shared.lock().endpoint.losses()
    }

    /// Returns how many UDP packets the operating system refused because their destination
    /// could not be reached (the peer's host or network is unreachable, its port refuses, or its
    /// address is unusable). One UDP packet can carry several MIDI packets, so this is not a count
    /// of events.
    #[must_use]
    pub fn refused_sends(&self) -> Losses {
        self.shared.lock().refused
    }

    /// Ends every Session by sending a Bye with the reason Power Down (M2-124 section 6.16,
    /// Table 27), and then lets [`LinkLoop::run`] return.
    ///
    /// M2-124 section 6.16 says a Bye "should be sent repeatedly until a Bye Reply Command is
    /// received, or until a timeout occurs". This method sends the first Bye and returns without
    /// waiting; the loop repeats each Bye until its Bye Reply arrives or the repeat timeout
    /// passes ([`Builder::repeat_timeout`]), and then `run` returns `Ok`. Without a running loop
    /// the Bye is sent once. A send after this finds no Session established.
    ///
    /// Dropping the link closes it. Closing a link that is already closed does nothing.
    pub fn close(&self) {
        let mut locked = self.shared.lock();
        if locked.closed {
            return;
        }
        locked.closed = true;
        locked.endpoint.power_down(self.shared.clock.now());
        // Nobody is left to tell of a Bye that cannot be sent.
        let _ = locked.send_all(|t| self.shared.socket.send_to(&t.udp_packet, t.to).map(drop));
        drop(locked);
        self.shared.wake_loop();
    }
}

impl<E: Role + Send + 'static> Drop for NetworkLink<E> {
    fn drop(&mut self) {
        self.close();
    }
}

/// Receives UDP packets for a [`NetworkLink`] and keeps its protocol timers running.
///
/// [`NetworkLink::connect`] and [`NetworkLink::host`] return it; it does nothing until you call
/// [`run`](Self::run) on a thread.
#[must_use = "the link is fed only while its loop runs"]
pub struct LinkLoop<E: Role + Send + 'static> {
    shared: Arc<Shared<E>>,
}

impl<E: Role + Send + 'static> core::fmt::Debug for LinkLoop<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LinkLoop").finish_non_exhaustive()
    }
}

impl<E: Role + Send + 'static> LinkLoop<E> {
    /// Feeds the link what its socket receives and keeps its timers running, until the link is
    /// closed and its Byes are answered.
    ///
    /// This call blocks, so run it on a thread you own. The loop waits for incoming UDP packets for
    /// as long as the next protocol timer allows, but never longer than the builder's
    /// [`longest_wait`](Builder::longest_wait) and never shorter than its
    /// [`shortest_wait`](Builder::shortest_wait).
    ///
    /// After [`NetworkLink::close`] the loop keeps running, so that each Bye is repeated until
    /// its Bye Reply arrives or the repeat timeout passes (M2-124 section 6.16); then it returns.
    /// A closed link takes no UDP packet from a peer it has no Session with.
    ///
    /// # Errors
    ///
    /// Returns `Ok(())` once the link is closed and holds no Session. Any other return is an
    /// error of the socket: its address, its read timeout, a read, or a send of what the
    /// endpoint queued.
    pub fn run(self) -> io::Result<()> {
        let Shared {
            socket,
            clock,
            waits,
            ..
        } = &*self.shared;
        let local = socket.local_addr()?;
        // Room for the largest UDP packet: a longer one is cut and its trailing commands refused,
        // never read past the buffer.
        let mut buffer = vec![0; 2 * MAX_UDP_PACKET_BYTES];
        loop {
            let wait = {
                let locked = self.shared.lock();
                if locked.closed && locked.endpoint.is_idle() {
                    return Ok(());
                }
                locked
                    .endpoint
                    .deadline()
                    .and_then(|at| clock.to_os(at))
                    .map_or(waits.longest, |at| {
                        at.saturating_duration_since(web_time::Instant::now())
                    })
                    .min(waits.longest)
                    .max(waits.shortest)
            };
            socket.set_read_timeout(Some(wait))?;
            let received = match socket.recv_from(&mut buffer) {
                Ok(received) => Some(received),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    None
                }
                // A previous send reached a port with nobody behind it.
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => None,
                Err(e) => return Err(e),
            };
            let mut locked = self.shared.lock();
            // One reading of the clock serves the whole turn.
            let now = clock.now();
            if let Some((len, from)) = received
                && !(len == 0 && from.port() == local.port())
                && (!locked.closed || locked.endpoint.has_session_with(from))
            {
                locked.endpoint.on_udp_packet(from, &buffer[..len], now);
            }
            locked.endpoint.on_timeout(now);
            locked.send_all(|t| socket.send_to(&t.udp_packet, t.to).map(drop))?;
        }
    }
}

#[cfg(test)]
mod tests;
