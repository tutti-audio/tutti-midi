//! [`NetworkLink`]: a Client or Host running over a `std::net::UdpSocket`, fed by a
//! [`LinkLoop`] the application runs on a thread of its choice.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tutti_ump::Instant;
use tutti_units::Losses;

use crate::Role;
use tutti_network_midi::{Client, Event, Host, Transmit};

/// The size past which a UDP packet should not go (M2-124 section 5.1.1).
const MAX_DATAGRAM_BYTES: usize = 1400;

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

/// What the lock guards: the endpoint and the count of datagrams the OS refused.
struct Locked<E> {
    endpoint: E,
    /// Datagrams dropped because the OS refused them for their destination.
    refused: Losses,
}

impl<E: Role> Locked<E> {
    /// Sends every datagram the endpoint has queued, in the order it queued them, through `send`.
    /// A datagram the OS refuses for its own destination is dropped and counted
    /// ([`is_per_destination`]); the rest still go.
    ///
    /// # Errors
    ///
    /// The first error that is the socket's, not a destination's. The datagrams after it are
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
/// cannot be used. UDP drops such a datagram and the link carries on; any other kind (a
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
    /// Set once the link is closed: the loop returns at its next turn.
    closed: AtomicBool,
    locked: Mutex<Locked<E>>,
}

impl<E> Shared<E> {
    /// The guard of the lock whether or not a panicking holder poisoned it: every holder leaves
    /// the endpoint consistent where it can panic (the endpoint's own calls).
    fn lock(&self) -> MutexGuard<'_, Locked<E>> {
        self.locked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends a blocking read of the loop by sending a zero-length datagram from the socket to
    /// itself: where the socket is bound to an unspecified address it is sent to loopback, which
    /// the socket receives on. The loop recognises it by its length and source port and does not
    /// pass it to the endpoint. A datagram that cannot be sent is not an error: the loop reads
    /// the clock again within its `longest_wait` anyway.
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
/// Create a link with [`NetworkLink::connect`] (a Client) or [`NetworkLink::host`] (a Host). Each
/// returns two values:
///
/// - the link, which you use to start and end Sessions and send MIDI ([`with`](Self::with)), to
///   read what happens ([`next_event`](Self::next_event): Sessions opening and closing, and MIDI
///   arriving) and to read error and loss counters;
/// - a [`LinkLoop`], which reads the socket. Nothing is received until you call
///   [`LinkLoop::run`], which blocks, so run it on its own thread.
///
/// If events arrive faster than you read them, the excess is discarded and counted in
/// [`dropped`](Self::dropped).
///
/// Dropping the link closes it: it sends a Bye to every Session and the loop returns.
///
/// # Examples
///
/// See the crate root for a Client link.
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
    /// Creates a link that runs `client` over `socket`.
    ///
    /// `socket` must already be bound; its address is the source address the Host sees. Returns
    /// the link and the [`LinkLoop`] to run on a thread. Nothing is sent or received until you
    /// call [`LinkLoop::run`]. To start a Session call [`with`](Self::with) and then
    /// [`Client::connect`].
    pub fn connect(socket: UdpSocket, client: Client) -> (Self, LinkLoop<Client>) {
        Self::over(socket, client)
    }
}

impl NetworkLink<Host> {
    /// Creates a link that runs `host` over `socket`.
    ///
    /// `socket` must already be bound: it is the port the Host listens on and sends from
    /// (M2-124 3.2). Returns the link and the [`LinkLoop`] to run on a thread. Nothing is sent or
    /// received until you call [`LinkLoop::run`].
    pub fn host(socket: UdpSocket, host: Host) -> (Self, LinkLoop<Host>) {
        Self::over(socket, host)
    }
}

impl<E: Role + Send + 'static> NetworkLink<E> {
    /// Creates a link over `socket`, which is the one source address the peer sees: a Host's
    /// listening port or a Client's own.
    fn over(socket: UdpSocket, endpoint: E) -> (Self, LinkLoop<E>) {
        let shared = Arc::new(Shared {
            socket,
            clock: Clock::new(),
            closed: AtomicBool::new(false),
            locked: Mutex::new(Locked {
                endpoint,
                refused: Losses::ZERO,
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

    /// Calls `f` with the [`Client`] or [`Host`] and the current time, then sends the datagrams
    /// the call produced, in order, before returning `f`'s result.
    ///
    /// Use it to start and end Sessions and to send MIDI, for example
    /// `link.with(|client, now| client.connect(now))`. The loop is woken if the call set a timer
    /// that falls due earlier than the one it waits for.
    ///
    /// If the operating system refuses a datagram because its destination cannot be reached (host
    /// unreachable, port closed) the datagram is dropped, as UDP allows, and counted in
    /// [`refused_sends`](Self::refused_sends).
    ///
    /// # Errors
    ///
    /// Any other error of the socket. `f` has run, and the datagrams after the one that failed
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
        let sent = locked.send_all(|t| self.shared.socket.send_to(&t.datagram, t.to).map(drop));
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
    pub fn dropped(&self) -> Losses {
        self.shared.lock().endpoint.dropped()
    }

    /// Returns how many UDP datagrams the operating system refused because their destination
    /// could not be reached (the peer's host or network is unreachable, its port refuses, or its
    /// address is unusable). One datagram can carry several MIDI packets, so this is not a count
    /// of events.
    #[must_use]
    pub fn refused_sends(&self) -> Losses {
        self.shared.lock().refused
    }

    /// Ends every Session by sending a Bye with the reason Power Down (M2-124 6.16), then makes
    /// [`LinkLoop::run`] return.
    ///
    /// The loop returns at its next turn; this method does not wait for it. A send after this
    /// finds no Session established. Dropping the link does the same, and closing a link that is
    /// already closed does nothing.
    pub fn close(&self) {
        if self.shared.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut locked = self.shared.lock();
        locked.endpoint.power_down(self.shared.clock.now());
        // Nobody is left to tell of a Bye that cannot be sent.
        let _ = locked.send_all(|t| self.shared.socket.send_to(&t.datagram, t.to).map(drop));
        drop(locked);
        self.shared.wake_loop();
    }
}

impl<E: Role + Send + 'static> Drop for NetworkLink<E> {
    fn drop(&mut self) {
        self.close();
    }
}

/// Receives datagrams for a [`NetworkLink`] and keeps its protocol timers running.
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
    /// closed.
    ///
    /// This call blocks, so run it on a thread you own. The loop waits for incoming datagrams for
    /// as long as the next protocol timer allows, but never longer than `longest_wait` and never
    /// shorter than `shortest_wait`. `longest_wait` is also how late the loop notices that the
    /// link was closed if the wake-up datagram is lost; 100 ms is a reasonable value.
    /// `shortest_wait` must not be zero (the socket refuses a zero read timeout); 1 ms is
    /// reasonable. M2-124 gives neither figure.
    ///
    /// # Errors
    ///
    /// Returns `Ok(())` once the link is closed. Any other return is an error of the socket: its
    /// address, its read timeout, a read, or a send of what the endpoint queued.
    pub fn run(self, longest_wait: Duration, shortest_wait: Duration) -> io::Result<()> {
        let Shared {
            socket,
            clock,
            closed,
            ..
        } = &*self.shared;
        let local = socket.local_addr()?;
        // Room for the largest datagram: a longer one is cut and its trailing commands refused,
        // never read past the buffer.
        let mut buffer = vec![0; 2 * MAX_DATAGRAM_BYTES];
        while !closed.load(Ordering::SeqCst) {
            let wait = self
                .shared
                .lock()
                .endpoint
                .deadline()
                .and_then(|at| clock.to_os(at))
                .map_or(longest_wait, |at| {
                    at.saturating_duration_since(web_time::Instant::now())
                })
                .min(longest_wait)
                .max(shortest_wait);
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
            // The link was closed while the loop read: its Bye is sent, and nothing is handled
            // after it.
            if closed.load(Ordering::SeqCst) {
                break;
            }
            let mut locked = self.shared.lock();
            // One reading of the clock serves the whole turn.
            let now = clock.now();
            if let Some((len, from)) = received
                && !(len == 0 && from.port() == local.port())
            {
                locked.endpoint.on_message(from, &buffer[..len], now);
            }
            locked.endpoint.on_timeout(now);
            locked.send_all(|t| socket.send_to(&t.datagram, t.to).map(drop))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
