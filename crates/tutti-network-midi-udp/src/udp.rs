//! [`NetworkLink`]: a [`Role`] over a `std::net::UdpSocket`, fed by a
//! [`LinkLoop`] the application runs on a thread of its choice.

use futures_core::Stream;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;
use tutti_units::Losses;
use web_time::Instant;

use crate::Role;
use crate::outbox::Outbox;
use crate::wakers::{WakeBuffer, WakerId, WakerSet};
use tutti_network_midi::{Client, Event, Host};

/// The size past which a UDP packet should not go (M2-124 section 5.1.1).
const MAX_DATAGRAM_BYTES: usize = 1400;

/// Why a [`NetworkLink`]'s socket loop ended: the socket's error, which the
/// loop could not carry on past.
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

    /// The kind of the socket's error.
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
    /// The futures waiting for an event.
    wakers: WakerSet,
    run: Run,
    /// When the socket loop next looks at the endpoint's clock at the latest.
    armed: Instant,
}

impl<E: Role> State<E> {
    /// Ends the link for good after `error` came from the socket: the stream
    /// ends and the loop stops at its next turn. The caller takes the wakers
    /// ([`Shared::wakers`]) and wakes them once it holds no lock.
    fn fail(&mut self, error: &io::Error) {
        if !matches!(self.run, Run::Ended(_)) {
            self.run = Run::Ended(LinkError::new(error));
        }
    }
}

struct Shared<E> {
    state: Mutex<State<E>>,
    /// What the endpoint queued and the socket has not taken. Locked only while the state lock is
    /// held or alone, never the other way round, so the order of the datagrams is the order the
    /// endpoint queued them in.
    outbox: Mutex<Outbox>,
    /// The room the wakers of a turn are collected in.
    wake_buffer: WakeBuffer,
}

impl<E> Shared<E> {
    /// The state's guard whether or not a panicking holder poisoned it: every
    /// holder leaves the state consistent where it can panic (the endpoint's
    /// own calls).
    fn state(&self) -> MutexGuard<'_, State<E>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every waker `state` holds, in a reused buffer: [`wake`](Self::wake) them once no lock is
    /// held.
    #[must_use = "wake them after releasing the lock"]
    fn wakers(&self, state: &mut State<E>) -> Vec<Waker> {
        let mut wakers = self.wake_buffer.take();
        state.wakers.take_all_into(&mut wakers);
        wakers
    }

    /// Wakes what [`wakers`](Self::wakers) took.
    fn wake(&self, wakers: Vec<Waker>) {
        self.wake_buffer.wake(wakers);
    }

    /// The outbox, holding what `state`'s endpoint queued: the right to send it, in order, once the
    /// state lock is released.
    fn outgoing(&self, state: &mut State<E>) -> MutexGuard<'_, Outbox>
    where
        E: Role,
    {
        let mut outbox = self.outbox.lock().unwrap_or_else(PoisonError::into_inner);
        outbox.take_from(|| state.endpoint.poll_transmit());
        outbox
    }
}

/// Sends what `outbox` holds through `socket`, with no state lock held.
fn send_all(outbox: &mut Outbox, socket: &UdpSocket) -> io::Result<()> {
    outbox.send(|transmit| socket.send_to(&transmit.datagram, transmit.to).map(drop))
}

/// A [`Role`] running over a UDP socket: a socket loop reads
/// datagrams, keeps the endpoint's clock and sends what the endpoint queues,
/// and the application reads the endpoint's [`Event`]s from [`events`](Self::events).
///
/// Fed by the link's [`LinkLoop`], which [`connect`](Self::connect) or [`host`](Self::host) returns beside
/// the link and the application runs on a thread it picks: the link has
/// nothing else to drive. The loop holds the endpoint only while it feeds it.
/// The application hands the endpoint UMP, or ends a Session, through
/// [`with`](Self::with), which sends what the call queued before it returns.
///
/// The link holds no queue of its own: the events are the endpoint's, held at
/// most as many as its cap and counted in [`dropped`](Self::dropped) when it
/// drops one.
///
/// Dropping the link stops the loop: [`LinkLoop::run`] leaves its read within
/// 100 ms of the drop (at once when the poke it is sent lands) and returns,
/// closing its socket handle. Dropping the link first sends a Bye
/// ([`Role::close_all`]) to every Session it holds.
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
    /// A Client's link over `socket`, the one source address the Host sees, and the
    /// [`LinkLoop`] that feeds it. Nothing runs until the application calls [`LinkLoop::run`];
    /// the Client invites the Host it was built for when told to
    /// ([`with`](Self::with), then `Client::connect`).
    ///
    /// # Errors
    ///
    /// The error from duplicating the socket.
    pub fn connect(socket: UdpSocket, client: Client) -> io::Result<(Self, LinkLoop<Client>)> {
        Self::over(socket, client)
    }
}

impl NetworkLink<Host> {
    /// A Host's link over `socket`, the port it listens on and sends from (M2-124 3.2), and the
    /// [`LinkLoop`] that feeds it. Nothing runs until the application calls [`LinkLoop::run`].
    ///
    /// # Errors
    ///
    /// The error from duplicating the socket.
    pub fn host(socket: UdpSocket, host: Host) -> io::Result<(Self, LinkLoop<Host>)> {
        Self::over(socket, host)
    }
}

impl<E: Role + Send + 'static> NetworkLink<E> {
    /// A link over `socket`, which is the one source address the peer sees: a
    /// Host's listening port, a Client's own, and the [`LinkLoop`] that feeds
    /// it. Nothing runs until the application calls [`LinkLoop::run`].
    ///
    /// # Errors
    ///
    /// The error from duplicating the socket.
    fn over(socket: UdpSocket, endpoint: E) -> io::Result<(Self, LinkLoop<E>)> {
        let task_socket = socket.try_clone()?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                endpoint,
                wakers: WakerSet::new(),
                run: Run::Running,
                armed: Instant::now(),
            }),
            outbox: Mutex::new(Outbox::new()),
            wake_buffer: WakeBuffer::new(),
        });
        // The guard is in the loop from the start: a loop dropped before it
        // runs still ends the stream.
        let ending = Ending {
            shared: shared.clone(),
            cause: None,
        };
        let link = Self { shared, socket };
        Ok((
            link,
            LinkLoop {
                ending,
                socket: task_socket,
            },
        ))
    }

    /// The address the socket is bound to.
    ///
    /// # Errors
    ///
    /// The error from the socket.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Runs `f` on the endpoint at the current time, on the caller's thread,
    /// then sends what it queued. The socket loop is told of an earlier
    /// deadline the call set.
    ///
    /// `f` runs under the link's lock: calling one of the link's own methods
    /// from inside it deadlocks.
    ///
    /// A datagram the OS refuses for its destination is dropped and counted in
    /// [`refused_sends`](Self::refused_sends), as UDP does. An error that is the
    /// socket's ends the link: the stream ends and
    /// [`error`](Self::error) says why.
    pub fn with<R>(&self, f: impl FnOnce(&mut E, Instant) -> R) -> R {
        let mut state = self.shared.state();
        let now = Instant::now();
        let result = f(&mut state.endpoint, now);
        let mut outbox = self.shared.outgoing(&mut state);
        // The call may have queued an event, or ended a Session.
        let mut wakers = self.shared.wakers(&mut state);
        let earlier = state.endpoint.deadline().is_some_and(|at| at < state.armed);
        drop(state);
        let sent = send_all(&mut outbox, &self.socket);
        drop(outbox);
        if let Err(error) = sent {
            let mut state = self.shared.state();
            state.fail(&error);
            state.wakers.take_all_into(&mut wakers);
        }
        self.shared.wake(wakers);
        if earlier {
            self.poke();
        }
        result
    }

    /// The link's events as a [`Stream`], the oldest first.
    ///
    /// It ends (`None`) once the socket loop has ended and the queue is
    /// empty; [`error`](Self::error) says why.
    pub fn events(&self) -> NetworkEvents<'_, E> {
        NetworkEvents {
            link: self,
            id: None,
        }
    }

    /// Why the socket loop ended, or `None` while it runs.
    #[must_use]
    pub fn error(&self) -> Option<LinkError> {
        match &self.shared.state().run {
            Run::Ended(ended) => Some(ended.clone()),
            Run::Running | Run::Stopping => None,
        }
    }

    /// The events queued now, taken as iterated; never blocks.
    pub fn pending(&self) -> PendingEvents<'_, E> {
        PendingEvents { link: self }
    }

    /// The events dropped before the application read them
    /// ([`Role::dropped`]).
    #[must_use]
    pub fn dropped(&self) -> Losses {
        self.shared.state().endpoint.dropped()
    }

    /// The datagrams (not events: one carries several) dropped because the OS
    /// refused them for their destination (the peer's host or network is
    /// unreachable, its port refuses, its address is unusable), each
    /// [lost](Losses::lost).
    #[must_use]
    pub fn refused_sends(&self) -> Losses {
        self.shared
            .outbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sends_failed()
    }

    /// Ends the link: a Bye ([`Role::close_all`]) to every Session, then
    /// the socket loop is told to stop, which it does within 100 ms (at once when
    /// the poke it is sent lands). Nothing waits for it. The stream ends once the
    /// loop has, and a send after this finds no Session established.
    ///
    /// Dropping the link does the same, and a link that was closed is not closed
    /// again.
    pub fn close(&self) {
        let mut state = self.shared.state();
        if !state.run.is_running() {
            return;
        }
        state.endpoint.close_all(Instant::now());
        let mut outbox = self.shared.outgoing(&mut state);
        state.run = Run::Stopping;
        let wakers = self.shared.wakers(&mut state);
        drop(state);
        // Nobody is left to tell of a Bye that cannot be sent.
        let _ = send_all(&mut outbox, &self.socket);
        drop(outbox);
        self.shared.wake(wakers);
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
        let wakers = {
            let mut state = self.shared.state();
            if !matches!(state.run, Run::Ended(_)) {
                state.run = Run::Ended(cause);
            }
            self.shared.wakers(&mut state)
        };
        self.shared.wake(wakers);
    }
}

/// The socket loop of a [`NetworkLink`]: it reads datagrams for the endpoint,
/// keeps its clock and sends what it queues, until the link stops it or the
/// socket fails. [`NetworkLink::connect`] or [`NetworkLink::host`] returns it; nothing happens until
/// [`run`](Self::run).
///
/// Dropping it unrun ends the link's stream, as a loop that returned does.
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
    /// Feeds the link until it is closed or dropped, or the socket fails, then
    /// returns. It blocks in a read of at most `longest_wait` at a time (when the endpoint has
    /// no deadline of its own, and the bound on how late a stop is seen) and at least
    /// `shortest_wait`, so the application runs it on a thread of its own. M2-124 gives neither
    /// figure. `shortest_wait` is not zero: a socket read timeout of zero is refused, which ends
    /// the loop with the socket's error. However it ends (a panic in the endpoint included), the
    /// link's stream ends and [`NetworkLink::error`] says why.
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
            let now = Instant::now();
            let wait = state
                .endpoint
                .deadline()
                .map_or(longest_wait, |at| at.saturating_duration_since(now))
                .min(longest_wait)
                .max(shortest_wait);
            state.armed = now + wait;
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
        let now = Instant::now();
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
        let wakers = worked.then(|| shared.wakers(&mut state));
        drop(state);
        let sent = send_all(&mut outbox, socket);
        drop(outbox);
        if let Some(wakers) = wakers {
            shared.wake(wakers);
        }
        sent?;
    }
}

/// The events of a [`NetworkLink`] as a [`Stream`]: [`NetworkLink::events`].
///
/// Fed by the link's [`LinkLoop`]: nothing to drive. The loop wakes it when an
/// event is queued or the loop ends. It
/// yields the oldest queued event; once the loop has ended and the queue is
/// empty it yields `None`, and keeps yielding it. [`NetworkLink::error`]
/// says why the loop ended.
///
/// Several streams of one link share the endpoint's queue: each event goes to one of them.
#[must_use = "a stream does nothing until it is polled"]
pub struct NetworkEvents<'a, E: Role + Send + 'static> {
    link: &'a NetworkLink<E>,
    /// The id of the waker this registered, until it is woken, resolved or
    /// dropped.
    id: Option<WakerId>,
}

impl<E: Role + Send + 'static> core::fmt::Debug for NetworkEvents<'_, E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NetworkEvents").finish_non_exhaustive()
    }
}

impl<E: Role + Send + 'static> Stream for NetworkEvents<'_, E> {
    type Item = Event;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Event>> {
        let this = self.get_mut();
        let mut state = this.link.shared.state();
        let ready = match state.endpoint.poll_event() {
            Some(event) => Some(Some(event)),
            None => matches!(state.run, Run::Ended(_)).then_some(None),
        };
        if let Some(output) = ready {
            let old = this.id.take().and_then(|id| state.wakers.forget(id));
            drop(state);
            drop(old);
            return Poll::Ready(output);
        }
        // The replaced waker is dropped once the lock is released.
        let old = state.wakers.register(&mut this.id, cx.waker());
        drop(state);
        drop(old);
        Poll::Pending
    }
}

impl<E: Role + Send + 'static> Drop for NetworkEvents<'_, E> {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            let old = self.link.shared.state().wakers.forget(id);
            drop(old);
        }
    }
}

/// The events of a [`NetworkLink`] queued now, taken as they are read:
/// [`NetworkLink::pending`].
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
        self.link.shared.state().endpoint.poll_event()
    }
}

#[cfg(test)]
mod tests;
