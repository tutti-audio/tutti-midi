//! [`NetworkLink`]: a Client or Host running over a `std::net::UdpSocket`, fed by a thread the
//! link starts and owns.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::TrySendError;
use std::sync::{Arc, MutexGuard};
use std::time::Duration;
use thread_priority::{ThreadPriority, set_current_thread_priority};
use tutti_rt_lock::Mutex;
use tutti_rt_panic::{Fuse, Fused};
use tutti_ump::Instant;
use tutti_units::Losses;

use crate::queue::Queue;
use crate::{Error, Role};
use tutti_network_midi::{Client, EndpointIdentity, Event, Host, Transmit, bye, session};
use tutti_ump::Ump;

mod builder;
mod schedule;

pub use builder::Builder;
use schedule::Schedule;

/// The name of the thread a link starts.
const THREAD_NAME: &str = "tutti-network-midi-udp";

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

/// The application's wake-up hook ([`Builder::notify`]).
#[derive(Clone)]
pub(crate) struct Notify(pub(crate) Arc<dyn Fn() + Send + Sync + 'static>);

impl core::fmt::Debug for Notify {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Notify(..)")
    }
}

/// An event of the link and the time it arrived: what [`NetworkLink::next_event`] returns.
///
/// `at` is an instant of the link's clock ([`NetworkLink::now`]), the one reading the thread took
/// for the turn in which the endpoint raised `event`. Instants of two links do not compare (see
/// the crate's "Time" section).
///
/// # Examples
///
/// ```no_run
/// # use tutti_network_midi_udp::{NetworkLink, Arrival};
/// # fn demo(link: NetworkLink<tutti_network_midi::Client>) {
/// while let Some(Arrival { event, at }) = link.next_event() {
///     println!("{event:?} at {} us", at.as_micros());
/// }
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrival {
    /// What happened: a Session changed, or MIDI arrived.
    pub event: Event,
    /// When the link's thread, or the call that raised it, took the event from the endpoint.
    pub at: Instant,
}

/// Whether an event reports a Session's life rather than carrying data; a full queue keeps these
/// before the others, as the endpoint's does.
const fn is_lifecycle(event: &Event) -> bool {
    // No wildcard: a variant the spec crate adds fails to compile here until it is classed.
    match event {
        Event::Established { .. }
        | Event::Invitation { .. }
        | Event::Closed { .. }
        | Event::AuthenticationFailed { .. }
        | Event::CryptoNonceError { .. } => true,
        Event::Ump { .. }
        | Event::UmpDataLost { .. }
        | Event::SessionReset { .. }
        | Event::Nak { .. } => false,
    }
}

/// What the lock guards: the endpoint, the events it raised and the time of each, the packets
/// `send_at` holds, the counts of what was lost, whether the link was closed and what ended its
/// thread.
struct Locked<E> {
    endpoint: E,
    /// The events taken from the endpoint and not yet read, oldest first, each with the time it
    /// was taken: the link's one bounded queue, of `event_capacity` entries.
    arrivals: Queue<Arrival>,
    /// The UMP packets of `send_at` waiting for their time.
    scheduled: Schedule,
    /// UDP packets dropped because the OS refused them for their destination.
    refused: Losses,
    /// UMP packets of `send_at` the endpoint refused when their time came.
    unsent: Losses,
    /// Set by `close`, or by the thread when it fails: the thread returns once the endpoint
    /// holds no Session.
    closed: bool,
    /// The error that ended the thread.
    failed: Option<Error>,
    /// Set by `Drop`: the thread ends without waiting for Bye Replies.
    abandoned: bool,
}

/// The longest and shortest the thread waits for a UDP packet in one read.
#[derive(Clone, Copy, Debug)]
struct Waits {
    longest: Duration,
    shortest: Duration,
}

impl<E: Role> Locked<E> {
    fn new(endpoint: E, scheduled_capacity: usize, event_capacity: usize) -> Self {
        Self {
            endpoint,
            arrivals: Queue::new(event_capacity),
            scheduled: Schedule::new(scheduled_capacity),
            refused: Losses::ZERO,
            unsent: Losses::ZERO,
            closed: false,
            failed: None,
            abandoned: false,
        }
    }

    /// Moves every event the endpoint holds into `arrivals`, each stamped `now`, which is the
    /// reading of the clock the caller took under the lock. Called after every call that can make
    /// the endpoint raise an event, so the endpoint's own queue is empty between calls and each
    /// event carries the time it was read. A full `arrivals` evicts or drops as
    /// [`Queue::push`] says: the events of a Session's life are kept before the data events, as
    /// the endpoint keeps them.
    fn collect(&mut self, now: Instant) {
        while let Some(event) = self.endpoint.next_event() {
            self.arrivals
                .push(Arrival { event, at: now }, |held| is_lifecycle(&held.event));
        }
    }

    /// What was lost: the endpoint's count (its own queue, in a burst past the capacity within one
    /// call) and this link's queue's.
    fn losses(&self) -> Losses {
        self.endpoint.losses() + self.arrivals.lost()
    }

    /// The earliest time the thread has work at: the endpoint's deadline or the time of the
    /// earliest scheduled packets.
    fn due(&self) -> Option<Instant> {
        match (self.endpoint.deadline(), self.scheduled.next_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Lets time pass to `now`: runs the endpoint's timers, then hands it the scheduled packets whose
    /// time has come, earliest first. A scheduled send the endpoint refuses is counted in `unsent`.
    /// Returns whether a timer was due, which can queue an event.
    fn turn(&mut self, now: Instant) -> bool {
        let fired = self.endpoint.deadline().is_some_and(|due| due <= now);
        self.endpoint.on_timeout(now);
        while let Some(entry) = self.scheduled.take_due(now) {
            if self
                .endpoint
                .send_packets(now, entry.peer, &entry.packets)
                .is_err()
            {
                self.unsent += Losses::lost(u64::try_from(entry.packets.len()).unwrap_or(u64::MAX));
            }
        }
        fired
    }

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

/// Whether the thread, which waits for the deadline it read before a call, must read it again:
/// the call set a deadline that falls due before the one it waits for. A deadline where there
/// was none is earlier.
fn moved_earlier(before: Option<Instant>, after: Option<Instant>) -> bool {
    match (before, after) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(before), Some(after)) => after < before,
    }
}

/// What the link and its thread share.
struct Shared<E> {
    socket: UdpSocket,
    clock: Clock,
    waits: Waits,
    locked: Mutex<Locked<E>>,
    notify: Option<Notify>,
}

impl<E> Shared<E> {
    /// The guard of the lock; `tutti_rt_lock` answers it whether or not a panicking holder
    /// poisoned it, and every holder leaves the endpoint consistent where it can panic (the
    /// endpoint's own calls).
    fn lock(&self) -> MutexGuard<'_, Locked<E>> {
        self.locked.lock()
    }

    /// Calls the application's hook, if any. Never called with the lock held, so the hook may
    /// call the link.
    fn notify(&self) {
        if let Some(Notify(notify)) = &self.notify {
            notify();
        }
    }

    /// Ends a blocking read of the thread by sending a zero-length UDP packet from the socket to
    /// itself: where the socket is bound to an unspecified address it is sent to loopback, which
    /// the socket receives on. The thread recognises it by its length and source port and does
    /// not pass it to the endpoint. A UDP packet that cannot be sent is not an error: the thread
    /// reads the clock again within its longest wait anyway.
    fn wake_thread(&self) {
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
/// returns the link. The link starts one thread, named `tutti-network-midi-udp`, that reads the
/// socket and runs the Session timers, and owns it: [`close`](Self::close), and dropping the
/// link, stop it and join it. Nothing about the thread is in the API.
///
/// With the link you send MIDI ([`send`](NetworkLink::send), [`send_at`](Self::send_at)), end
/// Sessions ([`close`](Self::close)), read what happens ([`next_event`](Self::next_event):
/// Sessions opening and closing, and MIDI arriving) and read error and loss counters.
/// [`Builder::notify`] sets a hook that says an event may be waiting, so the application need
/// not poll `next_event`.
///
/// If events arrive faster than you read them, the queue of
/// [`event_capacity`](Builder::event_capacity) entries drops the excess as that setting says and
/// counts it in [`losses`](Self::losses).
///
/// The thread asks the OS for the highest priority it will give (best effort: a refusal leaves it
/// at normal priority). If it fails (its socket reports an error) or panics, the link is closed,
/// the [`Builder::notify`] hook is called and [`error`](Self::error) returns [`Error::Socket`]
/// or [`Error::Panicked`].
///
/// `NetworkLink` is `Send` and `Sync`: every method takes `&self`, so a link can be shared
/// between threads (in an `Arc`), and `close` can be called from any of them.
///
/// # Closing and dropping
///
/// [`close`](Self::close) is the graceful end: the Bye is repeated until its Bye Reply arrives or
/// the repeat timeout passes. Dropping the link sends the Bye once, stops the thread and joins
/// it without waiting for a reply; a peer that misses that one Bye ends the Session by its own
/// timeout.
///
/// # Examples
///
/// See the [crate root](crate) for a Client and a Host.
pub struct NetworkLink<E: Role + Send + 'static> {
    shared: Arc<Shared<E>>,
    /// The thread, until `close` takes it to join it.
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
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
    /// The link starts its thread here; the Host's answer arrives as an event.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidInput`] if `host_addr` yields no address; otherwise [`Error::Socket`] for
    /// resolving it, binding the socket or sending the Invitation, and [`Error::Thread`] if the
    /// thread cannot start.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_network_midi::EndpointIdentity;
    /// use tutti_network_midi_udp::NetworkLink;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let link = NetworkLink::connect("192.168.1.20:5673", identity)?;
    /// // The Host's answer arrives as an `Event::Established`.
    /// while link.next_event().is_none() {
    ///     std::thread::yield_now();
    /// }
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn connect(
        host_addr: impl ToSocketAddrs,
        identity: EndpointIdentity,
    ) -> Result<Self, Error> {
        Builder::new().connect(host_addr, identity)
    }

    /// Sends `packets` to the Host.
    ///
    /// # Errors
    ///
    /// [`Error::Endpoint`] if no Session is Established, and [`Error::Socket`] if the socket
    /// failed to send. When both happen the socket's error is returned. [`Error::Closed`] if the
    /// link is closed; [`Error::Endpoint`] is for an open link with no Established Session.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use tutti_network_midi_udp::NetworkLink;
    /// # use tutti_ump::Ump;
    /// # fn demo(link: NetworkLink<tutti_network_midi::Client>) -> Result<(), tutti_network_midi_udp::Error> {
    /// let note_on = Ump::masked([0x4090_0000 | (60 << 8), 0x8000_0000, 0, 0]);
    /// link.send(&[note_on])?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        self.with(|client, now| client.send(now, packets))?
            .map_err(Error::Endpoint)
    }

    /// Sends `packets` to the Host at `at`, an instant of this link's clock
    /// ([`now`](Self::now)). Network MIDI 2.0 carries no delivery time, so the link's thread
    /// holds the packets and sends them when `at` comes; an `at` already past sends them now.
    /// Packets scheduled for one time go out in the order given, and those for an earlier time first.
    ///
    /// Scheduled packets are counted by [`scheduled`](Self::scheduled), at most
    /// [`scheduled_capacity`](Builder::scheduled_capacity) at once. Whether a Session is Established is
    /// known only when `at` comes: UMP packets the endpoint refuses then are dropped and counted
    /// in [`unsent`](Self::unsent).
    ///
    /// # Errors
    ///
    /// [`TrySendError::Full`] with every packet of the call if holding them would pass the
    /// [`scheduled_capacity`](Builder::scheduled_capacity), and [`TrySendError::Disconnected`] with every
    /// packet if the link is closed; none of them is scheduled.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use tutti_network_midi_udp::NetworkLink;
    /// # use tutti_ump::Ump;
    /// # fn demo(link: NetworkLink<tutti_network_midi::Client>, note_on: Ump) {
    /// // 20 ms from now, on the link's clock.
    /// let at = link.now() + std::time::Duration::from_millis(20);
    /// if let Err(refused) = link.send_at(at, &[note_on]) {
    ///     eprintln!("not scheduled: {refused}");
    /// }
    /// # }
    /// ```
    pub fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<Vec<Ump>>> {
        self.hold(at, None, packets)
    }

    /// Returns the Session State with respect to the Host (M2-124 section 6.1): `Idle` until
    /// the Invitation is answered, `EstablishedSession` while MIDI can flow, and `Idle` again once the
    /// Session has ended. It wraps [`Client::state`].
    #[must_use]
    pub fn state(&self) -> session::State {
        self.shared.lock().endpoint.state()
    }

    /// Returns who the Host says it is, once it has accepted the Invitation (M2-124 section
    /// 6.5), or `None` before that. It wraps [`Client::remote`].
    #[must_use]
    pub fn remote(&self) -> Option<EndpointIdentity> {
        self.shared.lock().endpoint.remote()
    }

    /// Ends the Session with a Bye whose reason is "User terminated session" (M2-124 section
    /// 6.16, Table 27) and keeps the link open: its thread repeats the Bye until the Host
    /// answers or the repeat timeout passes, and the link can no longer send until it is made
    /// anew. [`close`](Self::close) is the end of the whole link, with the reason Power Down. It
    /// wraps [`Client::close`].
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if the socket failed to
    /// send.
    pub fn close_session(&self) -> Result<(), Error> {
        self.with(|client, now| client.close(now, bye::Reason::UserTerminatedSession))
    }

    /// Asks the Host to restart the numbering of UMP Data Commands at both ends (M2-124
    /// section 6.11). UMP already queued is kept. It wraps [`Client::session_reset`].
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if the socket failed to
    /// send.
    pub fn session_reset(&self) -> Result<(), Error> {
        self.with(|client, now| client.session_reset(now))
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
    /// The link starts its thread here; UDP packets are received from then on.
    ///
    /// [`OsNonceSource`]: crate::OsNonceSource
    ///
    /// # Errors
    ///
    /// [`Error::InvalidInput`] if `bind_addr` yields no address; otherwise [`Error::Socket`]
    /// if the socket cannot be bound and [`Error::Thread`] if the thread cannot start.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_network_midi::{EndpointIdentity, Event};
    /// use tutti_network_midi_udp::NetworkLink;
    ///
    /// let host = NetworkLink::host("0.0.0.0:5673", EndpointIdentity::new("Studio", "HOST-1")?)?;
    /// // Every Invitation waits for the application's answer.
    /// while let Some(arrival) = host.next_event() {
    ///     if let Event::Invitation { peer, .. } = arrival.event {
    ///         host.accept(peer)?;
    ///     }
    /// }
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn host(bind_addr: impl ToSocketAddrs, identity: EndpointIdentity) -> Result<Self, Error> {
        Builder::new().host(bind_addr, identity)
    }

    /// Sends `packets` to the Client at `peer`.
    ///
    /// # Errors
    ///
    /// [`Error::Endpoint`] if no Session is Established with `peer`, [`Error::Closed`] if the
    /// link is closed, and [`Error::Socket`] if the socket failed to send. When both the Session
    /// and the socket fail the socket's error is returned.
    pub fn send(&self, peer: SocketAddr, packets: &[Ump]) -> Result<(), Error> {
        self.with(|host, now| host.send(now, peer, packets))?
            .map_err(Error::Endpoint)
    }

    /// Sends `packets` to the Client at `peer` at `at`, an instant of this link's clock
    /// ([`now`](Self::now)); see [`NetworkLink::send_at`] of a Client for how they are scheduled.
    ///
    /// # Errors
    ///
    /// [`TrySendError::Full`] with every packet of the call if holding them would pass the
    /// [`scheduled_capacity`](Builder::scheduled_capacity), and [`TrySendError::Disconnected`] with every
    /// packet if the link is closed; none of them is scheduled.
    pub fn send_at(
        &self,
        at: Instant,
        peer: SocketAddr,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        self.hold(at, Some(peer), packets)
    }

    /// Accepts the Invitation of the Client at `peer`, which was reported as an
    /// [`Event::Invitation`]. Nothing happens if there is no such Invitation.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if the socket failed to
    /// send.
    ///
    /// # Examples
    ///
    /// See [`NetworkLink::host`].
    pub fn accept(&self, peer: SocketAddr) -> Result<(), Error> {
        self.with(|host, now| host.accept(now, peer))
    }

    /// Declines the Invitation of the Client at `peer`, which was reported as an
    /// [`Event::Invitation`]. Nothing happens if there is no such Invitation.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if the socket failed to
    /// send.
    pub fn reject(&self, peer: SocketAddr) -> Result<(), Error> {
        self.with(|host, now| host.reject(now, peer))
    }

    /// Ends the Session with the Client at `peer` with a Bye whose reason is "User terminated
    /// session" (M2-124 section 6.16, Table 27). Nothing happens if there is no such Session.
    ///
    /// The Bye is repeated until the Client answers with a Bye Reply or the repeat timeout
    /// passes, by the link's thread.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if the socket failed to
    /// send.
    pub fn close_session(&self, peer: SocketAddr) -> Result<(), Error> {
        self.with(|host, now| host.close(now, peer, bye::Reason::UserTerminatedSession))
    }

    /// Returns the Session State with respect to the Client at `peer` (M2-124 section 6.1);
    /// `Idle` for a peer the Host holds no Session with. It wraps [`Host::state`].
    #[must_use]
    pub fn state(&self, peer: SocketAddr) -> session::State {
        self.shared.lock().endpoint.state(peer)
    }

    /// Returns how many Clients the Host holds a Session, an open Invitation or a pending
    /// authentication with. It wraps [`Host::session_count`].
    #[must_use]
    pub fn session_count(&self) -> usize {
        self.shared.lock().endpoint.session_count()
    }

    /// Returns the address of each Client the Host holds a Session with, an Invitation still
    /// waiting for an answer included, in no particular order. It wraps [`Host::sessions`].
    #[must_use]
    pub fn sessions(&self) -> Vec<SocketAddr> {
        self.shared.lock().endpoint.sessions().collect()
    }

    /// Asks the Client at `peer` to restart the numbering of UMP Data Commands at both ends
    /// (M2-124 section 6.11). Nothing happens if there is no such Session. It wraps
    /// [`Host::session_reset`].
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if the socket failed to
    /// send.
    pub fn session_reset(&self, peer: SocketAddr) -> Result<(), Error> {
        self.with(|host, now| host.session_reset(now, peer))
    }
}

impl<E: Role + Send + 'static> NetworkLink<E> {
    /// Creates a link over `socket`, which is the one source address the peer sees: a Host's
    /// listening port or a Client's own. `clock` is the link's origin. No thread runs until
    /// [`start`](Self::start).
    fn over(socket: UdpSocket, clock: Clock, endpoint: E, figures: Figures) -> Self {
        let shared = Arc::new(Shared {
            socket,
            clock,
            waits: figures.waits,
            locked: Mutex::new(Locked::new(
                endpoint,
                figures.scheduled_capacity,
                figures.event_capacity,
            )),
            notify: figures.notify,
        });
        Self {
            shared,
            thread: Mutex::new(None),
        }
    }

    /// Starts the link's thread: it raises its own priority (best effort), then runs [`serve`]
    /// under a [`Fuse`], so a panic ends the thread as [`Error::Panicked`] and no further.
    fn start(self) -> Result<Self, Error> {
        let shared = Arc::clone(&self.shared);
        let handle = std::thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                // The socket thread is the input path: a refusal (no permission to raise) leaves
                // it at normal priority.
                let _ = set_current_thread_priority(ThreadPriority::Max);
                let ended = match Fuse::new().run(|| serve(&shared)) {
                    Fused::Ran(Ok(())) => None,
                    Fused::Ran(Err(error)) => Some(Error::socket(error)),
                    Fused::Panicked | Fused::Skipped => Some(Error::Panicked),
                };
                if let Some(error) = ended {
                    {
                        let mut locked = shared.lock();
                        locked.failed = Some(error);
                        locked.closed = true;
                    }
                    // The hook is the application's: a panic in it ends nothing more.
                    let _ = Fuse::new().run(|| shared.notify());
                }
            })
            .map_err(Error::thread)?;
        *self.thread.lock() = Some(handle);
        Ok(self)
    }

    /// Schedules `packets` for `at` and wakes the thread if that is now the earliest thing it waits
    /// for.
    fn hold(
        &self,
        at: Instant,
        peer: Option<SocketAddr>,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        let mut locked = self.shared.lock();
        if locked.closed {
            return Err(TrySendError::Disconnected(packets.to_vec()));
        }
        let before = locked.due();
        locked
            .scheduled
            .push(at, peer, packets)
            .map_err(TrySendError::Full)?;
        let earlier = moved_earlier(before, locked.due());
        drop(locked);
        if earlier {
            self.shared.wake_thread();
        }
        Ok(())
    }

    /// Returns the address the socket is bound to.
    ///
    /// # Errors
    ///
    /// [`Error::Socket`] if the socket cannot tell.
    pub fn local_addr(&self) -> Result<SocketAddr, Error> {
        self.shared.socket.local_addr().map_err(Error::socket)
    }

    /// Calls `f` with the endpoint and the current time, then sends the UDP packets the call
    /// produced, in order, before returning `f`'s result. The thread is woken if the call set a
    /// timer that falls due earlier than the one it waits for.
    ///
    /// If the operating system refuses a UDP packet because its destination cannot be reached (host
    /// unreachable, port closed) the UDP packet is dropped, as UDP allows, and counted in
    /// [`refused_sends`](Self::refused_sends).
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, checked under the lock `f` runs in: `f` does not
    /// run. [`Error::Socket`] for any other error of the socket. `f` has run, and the UDP packets
    /// after the one that failed are discarded.
    ///
    /// # Deadlocks
    ///
    /// `f` runs while the link's lock is held; calling another method of this link from inside
    /// `f` deadlocks.
    fn with<R>(&self, f: impl FnOnce(&mut E, Instant) -> R) -> Result<R, Error> {
        let mut locked = self.shared.lock();
        if locked.closed {
            return Err(Error::Closed);
        }
        let before = locked.due();
        let now = self.shared.clock.now();
        let result = f(&mut locked.endpoint, now);
        locked.collect(now);
        let sent = locked.send_all(|t| self.shared.socket.send_to(&t.udp_packet, t.to).map(drop));
        let earlier = moved_earlier(before, locked.due());
        drop(locked);
        if earlier {
            self.shared.wake_thread();
        }
        sent.map(|()| result).map_err(Error::socket)
    }

    /// Removes and returns the next [`Arrival`]: an [`Event`] of any peer, with the time it was
    /// read from the endpoint, oldest first, or `None` if there is none.
    ///
    /// It does not wait for an event; [`Builder::notify`] says when to call it. It takes the
    /// link's lock for a moment, which [`send`](NetworkLink::send) and the thread also hold
    /// (`send` across the socket's `send_to`), so it can wait that long behind them.
    ///
    /// A Host's link returns the events of every Client it has a Session with; the event names
    /// the peer. A Client's link reports [`Event::Established`] when the Host accepts; see
    /// [`Event`] for the rest.
    ///
    /// The time is the link's clock ([`now`](Self::now)) as the thread read it, under the lock, in
    /// the turn that took the event from the endpoint: the times of the arrivals of one link never
    /// go backwards. At most [`event_capacity`](Builder::event_capacity) arrivals are kept; see
    /// [`losses`](Self::losses) for what a full queue drops.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use tutti_network_midi_udp::NetworkLink;
    /// # fn demo(link: NetworkLink<tutti_network_midi::Host>) {
    /// while let Some(arrival) = link.next_event() {
    ///     println!("{:?} at {} us", arrival.event, arrival.at.as_micros());
    /// }
    /// # }
    /// ```
    pub fn next_event(&self) -> Option<Arrival> {
        self.shared.lock().arrivals.pop()
    }

    /// Returns the current time as an [`Instant`] counted from this link's origin, the same clock
    /// that stamps an [`Arrival`] and that [`send_at`](NetworkLink::send_at) takes.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.shared.clock.now()
    }

    /// Returns how many UMP packets [`send_at`](NetworkLink::send_at) holds for their time.
    #[must_use]
    pub fn scheduled(&self) -> usize {
        self.shared.lock().scheduled.len()
    }

    /// Returns how many events were dropped because the queue was full before you read them:
    /// the one figure of the link's queue and the endpoint's own (which is emptied at every call,
    /// so it drops only a burst past [`event_capacity`](Builder::event_capacity) within one).
    /// `lost` counts a data event that found the queue full and was refused; `evicted` counts a
    /// data event that was stored and then discarded to make room for an event of a Session's
    /// life (`Established`, `Invitation`, `Closed`, `AuthenticationFailed`,
    /// `CryptoNonceError`), which a full queue keeps before the others. Cumulative, never reset
    /// on read.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.shared.lock().losses()
    }

    /// Returns how many UDP packets the operating system refused because their destination
    /// could not be reached (the peer's host or network is unreachable, its port refuses, or its
    /// address is unusable). One UDP packet can carry several MIDI packets, so this is not a count
    /// of events.
    #[must_use]
    pub fn refused_sends(&self) -> Losses {
        self.shared.lock().refused
    }

    /// Returns how many UMP packets of [`send_at`](NetworkLink::send_at) were dropped because
    /// the endpoint refused them when their time came (no Session was Established then).
    #[must_use]
    pub fn unsent(&self) -> Losses {
        self.shared.lock().unsent
    }

    /// Returns whether the link is closed. Three things close it: [`close`](Self::close) was
    /// called, the thread ended on an error of the socket, or the thread panicked
    /// ([`error`](Self::error) says which of the last two). A closed link receives nothing from a
    /// peer it has no Session with.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.shared.lock().closed
    }

    /// Returns the error that ended the link's thread, or `None` while it runs and after a
    /// [`close`](Self::close) that ended it cleanly. Two things end it with an error:
    /// [`Error::Socket`] when the socket failed (its address, its read timeout, a read, or a send
    /// of what the endpoint queued) and [`Error::Panicked`] when the thread or the
    /// [`Builder::notify`] hook panicked. The hook is called when it happens. The error is a clone
    /// of the one recorded: it keeps its source.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.shared.lock().failed.clone()
    }

    /// Ends every Session gracefully: sends a Bye with the reason Power Down (M2-124 section
    /// 6.16, Table 27), repeats it until its Bye Reply arrives or the repeat timeout passes
    /// ([`Builder::repeat_timeout`]), then stops the link's thread and joins it.
    ///
    /// M2-124 section 6.16 says a Bye "should be sent repeatedly until a Bye Reply Command is
    /// received, or until a timeout occurs". This call returns once the Byes are answered or
    /// given up: at most about the repeat timeout. A send after this finds no Session
    /// established. Closing a link that is already closed does nothing, and called from the
    /// [`Builder::notify`] hook it does not wait for the thread it runs on.
    ///
    /// Dropping the link does not do this: see the [type](NetworkLink)'s notes on `Drop`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use tutti_network_midi_udp::NetworkLink;
    /// # fn demo(link: NetworkLink<tutti_network_midi::Client>) {
    /// link.close();
    /// assert!(link.is_closed());
    /// # }
    /// ```
    pub fn close(&self) {
        self.end(false);
    }

    /// Sends the Byes if the link is still open, then stops the thread and joins it; with
    /// `abandon` the thread ends without waiting for Bye Replies.
    fn end(&self, abandon: bool) {
        let mut locked = self.shared.lock();
        let newly = !locked.closed;
        if newly {
            locked.closed = true;
            let now = self.shared.clock.now();
            locked.endpoint.power_down(now);
            locked.collect(now);
            // Nobody is left to tell of a Bye that cannot be sent.
            let _ = locked.send_all(|t| self.shared.socket.send_to(&t.udp_packet, t.to).map(drop));
        }
        if abandon {
            locked.abandoned = true;
        }
        drop(locked);
        if newly || abandon {
            self.shared.wake_thread();
        }
        let handle = self.thread.lock().take();
        if let Some(handle) = handle
            && handle.thread().id() != std::thread::current().id()
        {
            // A panic of the thread is not this call's to report.
            let _ = handle.join();
        }
    }
}

impl<E: Role + Send + 'static> Drop for NetworkLink<E> {
    /// Sends each Bye once, stops the thread and joins it, without waiting for a Bye Reply, as
    /// dropping a `TcpStream` does not linger. The join is prompt. A peer that misses the one
    /// Bye ends the Session by its own timeout; use [`close`](NetworkLink::close) to repeat the
    /// Bye until it is answered.
    fn drop(&mut self) {
        self.end(true);
    }
}

/// The thread's body: feeds the endpoint what the socket receives and keeps its timers and the
/// scheduled sends running, until the link is closed and holds no Session.
///
/// The thread waits for incoming UDP packets for as long as the next deadline allows, but never
/// longer than the builder's [`longest_wait`](Builder::longest_wait) and never shorter than its
/// [`shortest_wait`](Builder::shortest_wait). It stops through a wake-up datagram (see
/// [`Shared::wake_thread`]) rather than a polled flag, with the longest wait as the backstop if
/// that datagram is lost.
///
/// # Errors
///
/// An error of the socket: its address, its read timeout, a read, or a send of what the endpoint
/// queued.
fn serve<E: Role + Send + 'static>(shared: &Shared<E>) -> io::Result<()> {
    let Shared {
        socket,
        clock,
        waits,
        ..
    } = shared;
    let local = socket.local_addr()?;
    // Room for the largest UDP packet: a longer one is cut and its trailing commands refused,
    // never read past the buffer.
    let mut buffer = vec![0; 2 * MAX_UDP_PACKET_BYTES];
    loop {
        let wait = {
            let locked = shared.lock();
            if locked.closed && (locked.abandoned || locked.endpoint.is_idle()) {
                return Ok(());
            }
            locked
                .due()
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
        let mut locked = shared.lock();
        // One reading of the clock serves the whole turn.
        let now = clock.now();
        let mut arrived = false;
        if let Some((len, from)) = received
            && !(len == 0 && from.port() == local.port())
            && (!locked.closed || locked.endpoint.has_session_with(from))
        {
            locked.endpoint.on_udp_packet(from, &buffer[..len], now);
            arrived = true;
        }
        let fired = locked.turn(now);
        locked.collect(now);
        let sent = locked.send_all(|t| socket.send_to(&t.udp_packet, t.to).map(drop));
        drop(locked);
        // After the unlock, so the hook may call the link.
        if arrived || fired {
            shared.notify();
        }
        sent?;
    }
}

/// The figures a link takes besides its endpoint and socket.
struct Figures {
    waits: Waits,
    scheduled_capacity: usize,
    event_capacity: usize,
    notify: Option<Notify>,
}

#[cfg(test)]
mod tests;
