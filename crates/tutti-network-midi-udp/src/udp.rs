//! [`NetworkLink`]: a Client or Host running over a `std::net::UdpSocket`, fed by a
//! [`LinkLoop`] the application runs on a thread of its choice.

use futures_core::Stream;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;
use tutti_ump::Instant;
use tutti_units::Losses;

use crate::Role;
use crate::outbox::Outbox;
use tutti_network_midi::{Client, Event, Host};

/// The size past which a UDP packet should not go (M2-124 section 5.1.1).
const MAX_DATAGRAM_BYTES: usize = 1400;

/// The reason a [`NetworkLink`] stopped: an error from its socket, or, with [`kind`](Self::kind)
/// `Other`, the loop ended in another way (it panicked, or it was dropped without being run).
///
/// See [`NetworkLink::error`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
#[error("the network link's socket failed ({kind:?}): {message}")]
pub struct LinkError {
    kind: io::ErrorKind,
    message: String,
}

impl LinkError {
    fn new(error: &io::Error) -> Self {
        Self {
            kind: error.kind(),
            message: error.to_string(),
        }
    }

    /// Returns the [`io::ErrorKind`] of the socket error.
    #[must_use]
    pub fn kind(&self) -> io::ErrorKind {
        self.kind
    }
}

/// Where a link's socket loop is in its life.
enum Run {
    /// The loop serves the endpoint.
    Running,
    /// The link was closed: the loop leaves at its next turn.
    Stopping,
    /// The loop is over, for the reason given: the stream ends once the endpoint's events are
    /// read.
    Ended(LinkError),
}

impl Run {
    fn is_running(&self) -> bool {
        matches!(self, Self::Running)
    }
}

struct State<E> {
    endpoint: E,
    /// The waker of the stream waiting for an event, until it is taken to be woken, replaced or
    /// dropped. The link has one stream, so it holds one place.
    waker: Option<Waker>,
    run: Run,
    /// When the socket loop next looks at the endpoint's clock at the latest.
    armed: Instant,
}

impl<E: Role> State<E> {
    /// Ends the link for good after `error` came from the socket: the stream
    /// ends and the loop stops at its next turn. The caller takes the waker
    /// ([`Shared::waker`]) and wakes it once it holds no lock.
    fn fail(&mut self, error: &io::Error) {
        if !matches!(self.run, Run::Ended(_)) {
            self.run = Run::Ended(LinkError::new(error));
        }
    }
}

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

    /// The instant the link's endpoint knows `at` by; microseconds past `u64::MAX` saturate.
    fn to_instant(self, at: web_time::Instant) -> Instant {
        let micros = at.saturating_duration_since(self.origin).as_micros();
        Instant::from_micros(u64::try_from(micros).unwrap_or(u64::MAX))
    }

    /// The OS instant of an endpoint's `deadline`, or `None` where it is past what the OS clock
    /// holds.
    fn to_os(self, deadline: Instant) -> Option<web_time::Instant> {
        self.origin
            .checked_add(Duration::from_micros(deadline.as_micros()))
    }

    /// The link's current instant.
    fn now(self) -> Instant {
        self.to_instant(web_time::Instant::now())
    }
}

struct Shared<E> {
    clock: Clock,
    state: Mutex<State<E>>,
    /// What the endpoint queued and the socket has not taken. Locked only while the state lock is
    /// held or alone, never the other way round, so the order of the datagrams is the order the
    /// endpoint queued them in.
    outbox: Mutex<Outbox>,
}

impl<E> Shared<E> {
    /// The state's guard whether or not a panicking holder poisoned it: every
    /// holder leaves the state consistent where it can panic (the endpoint's
    /// own calls).
    fn state(&self) -> MutexGuard<'_, State<E>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The waker `state` holds, if any: [`wake`] it once no lock is held, as a waker's code is
    /// arbitrary.
    #[must_use = "wake it after releasing the lock"]
    fn waker(state: &mut State<E>) -> Option<Waker> {
        state.waker.take()
    }

    /// The outbox, holding what `state`'s endpoint queued: the right to send it, in order, once the
    /// state lock is released.
    fn outgoing(&self, state: &mut State<E>) -> MutexGuard<'_, Outbox>
    where
        E: Role,
    {
        let mut outbox = self.outbox.lock().unwrap_or_else(PoisonError::into_inner);
        outbox.take_from(|| state.endpoint.next_transmit());
        outbox
    }
}

/// Wakes what [`Shared::waker`] took, with no lock held.
fn wake(waker: Option<Waker>) {
    if let Some(waker) = waker {
        waker.wake();
    }
}

/// Sends what `outbox` holds through `socket`, with no state lock held.
fn send_all(outbox: &mut Outbox, socket: &UdpSocket) -> io::Result<()> {
    outbox.send(|transmit| socket.send_to(&transmit.datagram, transmit.to).map(drop))
}

/// One end of a Network MIDI 2.0 connection over a UDP socket.
///
/// Create a link with [`NetworkLink::connect`] (a Client) or [`NetworkLink::host`] (a Host). Each
/// returns three values:
///
/// - the link, which you use to start and end Sessions and send MIDI ([`with`](Self::with)) and
///   to read error and loss counters;
/// - a [`LinkLoop`], which reads the socket. Nothing is received until you call
///   [`LinkLoop::run`], which blocks, so run it on its own thread;
/// - a [`NetworkEvents`] stream of what happens: Sessions opening and closing, and MIDI arriving.
///
/// If events arrive faster than you read them, the excess is discarded and counted in
/// [`dropped`](Self::dropped).
///
/// Dropping the link ends every Session (it sends a Bye) and stops the loop, which returns within
/// the `longest_wait` it was given.
///
/// # Examples
///
/// See the crate root for a Client link.
pub struct NetworkLink<E: Role + Send + 'static> {
    shared: Arc<Shared<E>>,
    /// The caller's handle: it sends what [`with`](Self::with) queued and
    /// pokes the loop. The loop reads through its own clone.
    socket: UdpSocket,
}

impl<E: Role + Send + 'static> core::fmt::Debug for NetworkLink<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NetworkLink")
            .field("local_addr", &self.socket.local_addr())
            .finish_non_exhaustive()
    }
}

impl NetworkLink<Client> {
    /// Creates a link that runs `client` over `socket`.
    ///
    /// `socket` must already be bound; its address is the source address the Host sees. Returns
    /// the link, the [`LinkLoop`] to run on a thread, and the [`NetworkEvents`] stream. Nothing is
    /// sent or received until you call [`LinkLoop::run`]. To start a Session call
    /// [`with`](Self::with) and then [`Client::connect`].
    ///
    /// # Errors
    ///
    /// Returns the error from [`UdpSocket::try_clone`] if the socket cannot be duplicated.
    pub fn connect(
        socket: UdpSocket,
        client: Client,
    ) -> io::Result<(Self, LinkLoop<Client>, NetworkEvents<Client>)> {
        Self::over(socket, client)
    }
}

impl NetworkLink<Host> {
    /// Creates a link that runs `host` over `socket`.
    ///
    /// `socket` must already be bound: it is the port the Host listens on and sends from
    /// (M2-124 3.2). Returns the link, the [`LinkLoop`] to run on a thread, and the
    /// [`NetworkEvents`] stream. Nothing is sent or received until you call [`LinkLoop::run`].
    ///
    /// # Errors
    ///
    /// Returns the error from [`UdpSocket::try_clone`] if the socket cannot be duplicated.
    pub fn host(
        socket: UdpSocket,
        host: Host,
    ) -> io::Result<(Self, LinkLoop<Host>, NetworkEvents<Host>)> {
        Self::over(socket, host)
    }
}

impl<E: Role + Send + 'static> NetworkLink<E> {
    /// Creates a link over `socket`, which is the one source address the peer sees: a Host's
    /// listening port or a Client's own.
    ///
    /// # Errors
    ///
    /// The error from duplicating the socket.
    fn over(socket: UdpSocket, endpoint: E) -> io::Result<(Self, LinkLoop<E>, NetworkEvents<E>)> {
        let task_socket = socket.try_clone()?;
        let clock = Clock::new();
        let shared = Arc::new(Shared {
            clock,
            state: Mutex::new(State {
                endpoint,
                waker: None,
                run: Run::Running,
                armed: clock.now(),
            }),
            outbox: Mutex::new(Outbox::new()),
        });
        // The guard is in the loop from the start: a loop dropped before it
        // runs still ends the stream.
        let ending = Ending {
            shared: shared.clone(),
            cause: None,
        };
        let events = NetworkEvents {
            shared: shared.clone(),
        };
        let link = Self { shared, socket };
        Ok((
            link,
            LinkLoop {
                ending,
                socket: task_socket,
            },
            events,
        ))
    }

    /// Returns the address the socket is bound to.
    ///
    /// # Errors
    ///
    /// The error from the socket.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Calls `f` with the [`Client`] or [`Host`] and the current time, then sends the datagrams
    /// the call produced before returning.
    ///
    /// Use it to start and end Sessions and to send MIDI, for example
    /// `link.with(|client, now| client.connect(now))`. The loop is told if the call set a timer
    /// that falls due earlier than the one it waits for.
    ///
    /// If the operating system refuses a datagram because its destination cannot be reached (host
    /// unreachable, port closed) the datagram is dropped, as UDP allows, and counted in
    /// [`refused_sends`](Self::refused_sends). Any other failure of the socket ends the link:
    /// the [`NetworkEvents`] stream ends and [`error`](Self::error) says why.
    ///
    /// # Deadlocks
    ///
    /// `f` runs while the link's internal lock is held; calling another method of this link from
    /// inside `f` deadlocks.
    pub fn with<R>(&self, f: impl FnOnce(&mut E, Instant) -> R) -> R {
        let mut state = self.shared.state();
        let now = self.shared.clock.now();
        let result = f(&mut state.endpoint, now);
        let mut outbox = self.shared.outgoing(&mut state);
        // The call may have queued an event, or ended a Session.
        let woken = Shared::waker(&mut state);
        let earlier = state.endpoint.deadline().is_some_and(|at| at < state.armed);
        drop(state);
        let sent = send_all(&mut outbox, &self.socket);
        drop(outbox);
        let failed = sent.err().and_then(|error| {
            let mut state = self.shared.state();
            state.fail(&error);
            Shared::waker(&mut state)
        });
        wake(woken);
        wake(failed);
        if earlier {
            self.poke();
        }
        result
    }

    /// Returns the current time as an [`Instant`] counted from this link's origin, the same clock
    /// [`with`](Self::with) gives its closure.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.shared.clock.now()
    }

    /// Returns the error that ended the link, or `None` while it is running.
    #[must_use]
    pub fn error(&self) -> Option<LinkError> {
        match &self.shared.state().run {
            Run::Ended(ended) => Some(ended.clone()),
            Run::Running | Run::Stopping => None,
        }
    }

    /// Returns an iterator over the events that have arrived and not yet been read, removing each
    /// as it is yielded. It never waits. An event read here is not delivered to the
    /// [`NetworkEvents`] stream.
    pub fn pending(&self) -> PendingEvents<'_, E> {
        PendingEvents { link: self }
    }

    /// Returns how many events were discarded because the queue was full before you read them.
    #[must_use]
    pub fn dropped(&self) -> Losses {
        self.shared.state().endpoint.dropped()
    }

    /// Returns how many UDP datagrams the operating system refused because their destination
    /// could not be reached (the peer's host or network is unreachable, its port refuses, or its
    /// address is unusable). One datagram can carry several MIDI packets, so this is not a count
    /// of events.
    #[must_use]
    pub fn refused_sends(&self) -> Losses {
        self.shared
            .outbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sends_failed()
    }

    /// Ends every Session by sending a Bye, then tells the [`LinkLoop`] to stop.
    ///
    /// The loop returns within the `longest_wait` it was given; this method does not wait for it.
    /// Once the loop has stopped the [`NetworkEvents`] stream ends, and a send after this finds no
    /// Session established. Dropping the link does the same, and closing a link that is already
    /// closed does nothing.
    pub fn close(&self) {
        let mut state = self.shared.state();
        if !state.run.is_running() {
            return;
        }
        state.endpoint.close_all(self.shared.clock.now());
        let mut outbox = self.shared.outgoing(&mut state);
        state.run = Run::Stopping;
        let woken = Shared::waker(&mut state);
        drop(state);
        // Nobody is left to tell of a Bye that cannot be sent.
        let _ = send_all(&mut outbox, &self.socket);
        drop(outbox);
        wake(woken);
        self.poke();
    }

    /// Wakes the socket loop from its read with a zero-length datagram from
    /// the socket to itself. A poke that cannot be sent is not an error: the
    /// loop looks at the clock within 100 ms anyway.
    fn poke(&self) {
        if let Ok(local) = self.socket.local_addr() {
            let _ = self.socket.send_to(&[], poke_addr(local));
        }
    }
}

impl<E: Role + Send + 'static> Drop for NetworkLink<E> {
    fn drop(&mut self) {
        self.close();
    }
}

/// Where a socket bound to `local` receives a datagram from itself: an
/// unspecified bound address is reached through loopback.
fn poke_addr(mut local: SocketAddr) -> SocketAddr {
    match local.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => local.set_ip(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        IpAddr::V6(ip) if ip.is_unspecified() => local.set_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)),
        _ => {}
    }
    local
}

/// Ends the link's stream when the socket loop is over, however it ends: the
/// socket's error, a stop, a panic in the endpoint, or the loop dropped
/// without running.
struct Ending<E> {
    shared: Arc<Shared<E>>,
    cause: Option<LinkError>,
}

impl<E> Drop for Ending<E> {
    fn drop(&mut self) {
        let cause = self.cause.take().unwrap_or_else(|| LinkError {
            kind: io::ErrorKind::Other,
            message: "the socket loop stopped".to_owned(),
        });
        let woken = {
            let mut state = self.shared.state();
            if !matches!(state.run, Run::Ended(_)) {
                state.run = Run::Ended(cause);
            }
            Shared::waker(&mut state)
        };
        wake(woken);
    }
}

/// Receives datagrams for a [`NetworkLink`] and keeps its protocol timers running.
///
/// [`NetworkLink::connect`] and [`NetworkLink::host`] return it; it does nothing until you call
/// [`run`](Self::run) on a thread. Dropping it without running it ends the link's
/// [`NetworkEvents`] stream.
#[must_use = "the link is fed only while its loop runs"]
pub struct LinkLoop<E: Role + Send + 'static> {
    ending: Ending<E>,
    socket: UdpSocket,
}

impl<E: Role + Send + 'static> core::fmt::Debug for LinkLoop<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LinkLoop").finish_non_exhaustive()
    }
}

impl<E: Role + Send + 'static> LinkLoop<E> {
    /// Runs the link until it is closed or dropped or its socket fails, then returns.
    ///
    /// This call blocks, so run it on a thread you own. The loop waits for incoming datagrams for
    /// as long as the next protocol timer allows, but never longer than `longest_wait` and never
    /// shorter than `shortest_wait`. `longest_wait` is also how late the loop notices that the
    /// link was closed; 100 ms is a reasonable value. `shortest_wait` must not be zero (the
    /// socket refuses a zero read timeout, which ends the loop with that error); 1 ms is
    /// reasonable. M2-124 gives neither figure.
    ///
    /// However the loop ends (a panic included) the [`NetworkEvents`] stream ends and
    /// [`NetworkLink::error`] says why.
    pub fn run(mut self, longest_wait: Duration, shortest_wait: Duration) {
        if let Err(error) = serve(
            &self.ending.shared,
            &self.socket,
            longest_wait,
            shortest_wait,
        ) {
            self.ending.cause = Some(LinkError::new(&error));
        }
    }
}

/// The read timeout the socket holds, so a turn whose wait is the same as the last turn's makes no
/// system call to set it again.
#[derive(Debug, Default)]
struct ReadTimeout {
    set: Option<Duration>,
}

impl ReadTimeout {
    /// Whether the socket must be given `wait`: it holds another.
    fn needs(&mut self, wait: Duration) -> bool {
        let changed = self.set != Some(wait);
        self.set = Some(wait);
        changed
    }

    /// Forgets what the socket holds, after a call to set it failed.
    fn forget(&mut self) {
        self.set = None;
    }
}

fn serve<E: Role>(
    shared: &Shared<E>,
    socket: &UdpSocket,
    longest_wait: Duration,
    shortest_wait: Duration,
) -> io::Result<()> {
    let local = socket.local_addr()?;
    let clock = shared.clock;
    // Room for the largest datagram: a longer one is cut and its trailing
    // commands refused, never read past the buffer.
    let mut buffer = vec![0; 2 * MAX_DATAGRAM_BYTES];
    let mut timeout = ReadTimeout::default();
    loop {
        let wait = {
            let mut state = shared.state();
            if !state.run.is_running() {
                return Ok(());
            }
            let os_now = web_time::Instant::now();
            let wait = state
                .endpoint
                .deadline()
                .and_then(|at| clock.to_os(at))
                .map_or(longest_wait, |at| at.saturating_duration_since(os_now))
                .min(longest_wait)
                .max(shortest_wait);
            state.armed = clock.to_instant(os_now + wait);
            wait
        };
        if timeout.needs(wait) {
            socket
                .set_read_timeout(Some(wait))
                .inspect_err(|_| timeout.forget())?;
        }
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
        let mut state = shared.state();
        // The link was dropped while the loop read: its Bye is sent, and
        // nothing is handled after it.
        if !state.run.is_running() {
            return Ok(());
        }
        // One reading of the clock serves the whole turn.
        let now = clock.now();
        // A zero-length datagram from the socket's own port is the link's
        // poke: it wakes the read and is not the endpoint's to see.
        let mut worked = false;
        if let Some((len, from)) = received
            && !(len == 0 && from.port() == local.port())
        {
            state.endpoint.on_message(from, &buffer[..len], now);
            worked = true;
        }
        // An event comes only of a datagram or of a deadline that is due.
        worked |= state.endpoint.deadline().is_some_and(|at| at <= now);
        state.endpoint.on_timeout(now);
        let mut outbox = shared.outgoing(&mut state);
        let woken = worked.then(|| Shared::waker(&mut state)).flatten();
        drop(state);
        let sent = send_all(&mut outbox, socket);
        drop(outbox);
        wake(woken);
        sent?;
    }
}

/// A [`Stream`] of the [`Event`]s of a [`NetworkLink`], oldest first: Sessions opening and
/// closing, and MIDI arriving.
///
/// There is one per link, returned by [`NetworkLink::connect`] or [`NetworkLink::host`]. It cannot
/// be cloned and does not borrow the link. It yields `None`, and keeps yielding it, once the
/// [`LinkLoop`] has ended and every queued event has been read; [`NetworkLink::error`] tells why
/// the loop ended.
///
/// # Examples
///
/// ```no_run
/// # use tutti_network_midi_udp::{NetworkEvents, Role};
/// # fn read_one<E: Role + Send + 'static>(mut events: NetworkEvents<E>) {
/// use futures_lite::StreamExt;
///
/// let first = futures_lite::future::block_on(events.next());
/// # let _ = first;
/// # }
/// ```
#[must_use = "a stream does nothing until it is polled"]
pub struct NetworkEvents<E: Role + Send + 'static> {
    shared: Arc<Shared<E>>,
}

impl<E: Role + Send + 'static> core::fmt::Debug for NetworkEvents<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NetworkEvents").finish_non_exhaustive()
    }
}

impl<E: Role + Send + 'static> Stream for NetworkEvents<E> {
    type Item = Event;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Event>> {
        let mut state = self.shared.state();
        let ready = match state.endpoint.next_event() {
            Some(event) => Some(Some(event)),
            None => matches!(state.run, Run::Ended(_)).then_some(None),
        };
        // A waker replaced or forgotten is dropped once the lock is released.
        let (old, poll) = match ready {
            Some(output) => (state.waker.take(), Poll::Ready(output)),
            None if state
                .waker
                .as_ref()
                .is_some_and(|held| held.will_wake(cx.waker())) =>
            {
                (None, Poll::Pending)
            }
            None => (state.waker.replace(cx.waker().clone()), Poll::Pending),
        };
        drop(state);
        drop(old);
        poll
    }
}

impl<E: Role + Send + 'static> Drop for NetworkEvents<E> {
    fn drop(&mut self) {
        let old = self.shared.state().waker.take();
        drop(old);
    }
}

/// An iterator over the events a [`NetworkLink`] has queued, returned by
/// [`NetworkLink::pending`].
///
/// Each event is removed as it is yielded, and iteration ends when none are queued. It never
/// waits.
pub struct PendingEvents<'a, E: Role + Send + 'static> {
    link: &'a NetworkLink<E>,
}

impl<E: Role + Send + 'static> core::fmt::Debug for PendingEvents<'_, E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PendingEvents").finish_non_exhaustive()
    }
}

impl<E: Role + Send + 'static> Iterator for PendingEvents<'_, E> {
    type Item = Event;

    fn next(&mut self) -> Option<Event> {
        self.link.shared.state().endpoint.next_event()
    }
}

#[cfg(test)]
mod tests;
