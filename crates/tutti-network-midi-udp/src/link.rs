//! [`NetworkLink`]: a Client or Host running over a `std::net::UdpSocket`, fed by a thread the
//! link starts and owns.

use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::sync::mpsc::TrySendError;
use tutti_rt_lock::Mutex;
use tutti_ump::Instant;
use tutti_units::Losses;

#[cfg(doc)]
use tutti_network_midi::Event;

use tutti_midi_time::Clock;

use crate::thread::join_unless_current;
use crate::{Error, Role};
use tutti_network_midi::{Client, EndpointIdentity, Host, bye, session};
use tutti_ump::Ump;

mod builder;
mod notify;
mod serve;
mod state;

pub use builder::Builder;
pub(crate) use notify::Notify;
use state::{Locked, Settings, Shared, has_moved_earlier};
pub use tutti_network_midi::Arrival;

/// How the link's thread ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    /// Once every Session has its Bye Reply or has timed out.
    AwaitByeReplies,
    /// Without waiting for a Bye Reply.
    Abandon,
}

/// One end of a Network MIDI 2.0 connection: a Client or a Host.
///
/// [`NetworkLink::connect`] makes a Client, which joins one Host. [`NetworkLink::host`] makes a
/// Host, which many Clients can join. Use a [`Builder`] to change a setting first.
///
/// With the link you send MIDI ([`send`](NetworkLink::send), [`send_at`](Self::send_at)) and read
/// what happens ([`next_event`](Self::next_event)): Sessions opening and closing, and MIDI
/// arriving. [`Builder::notify`] says when to read, so you need not poll.
///
/// # Examples
///
/// See the [crate's quick start](crate#quick-start) for a whole program. Once the Host has
/// accepted, a Client sends like this:
///
/// ```no_run
/// use tutti_network_midi_udp::tutti_network_midi::Client;
/// use tutti_network_midi_udp::tutti_ump::Ump;
/// use tutti_network_midi_udp::{Error, NetworkLink};
///
/// fn play_middle_c(link: &NetworkLink<Client>) -> Result<(), Error> {
///     link.send(&[Ump::masked([0x2090_3C64, 0, 0, 0])])
/// }
/// ```
///
/// # Lost events
///
/// If events arrive faster than you read them, the queue of
/// [`event_capacity`](Builder::event_capacity) events drops the excess and counts it in
/// [`losses`](Self::losses).
///
/// # Threads
///
/// The link starts one thread, named `tutti-network-midi-udp`, which reads the socket and runs the
/// Session timers.
///
/// If the socket fails or the thread panics, the link closes and calls the [`Builder::notify`]
/// function. [`error`](Self::error) then returns [`Error::Socket`] or [`Error::Panicked`]. A
/// failed link has no Session: it sends each peer one Bye, as far as the socket still sends, and
/// from then on reads as `Idle`, with no Host or Client.
///
/// `NetworkLink` is `Send` and `Sync`. Every method takes `&self`, so you can share it in an `Arc`
/// and call [`close`](Self::close) from any thread.
///
/// # Closing and dropping
///
/// [`close`](Self::close) is the polite end: it repeats its goodbye (a *Bye*) until the peer
/// answers, or the repeat timeout passes. Dropping the link sends the Bye once and does not wait.
/// A peer that misses it ends the Session by its own timeout.
///
/// # Platform-specific behavior
///
/// The link's thread asks the system for its highest thread priority. Where the system refuses,
/// for instance for lack of permission, the thread keeps its normal priority and nothing says so.
pub struct NetworkLink<E: Role> {
    shared: Arc<Shared<E>>,
    /// The thread, until `close` takes it to join it.
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl<E: Role> core::fmt::Debug for NetworkLink<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NetworkLink")
            .field("local_addr", &self.shared.socket.local_addr())
            .finish_non_exhaustive()
    }
}

impl NetworkLink<Client> {
    /// Creates a Client and invites the Host at `host_addr`, introducing itself as `identity`.
    ///
    /// `host_addr` is anything [`UdpSocket::connect`] takes, such as `"192.168.1.20:5673"`. The
    /// first address it resolves to is used. The Host's answer arrives later as an event, such as
    /// [`Event::Established`].
    ///
    /// It takes a free local port and the default settings; use [`Builder::connect`] to change
    /// them.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidInput`] if `host_addr` yields no address.
    /// - [`Error::Socket`] if resolving, binding or sending fails.
    /// - [`Error::Thread`] if the thread cannot start.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_network_midi_udp::NetworkLink;
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let link = NetworkLink::connect("192.168.1.20:5673", identity)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn connect(
        host_addr: impl ToSocketAddrs,
        identity: EndpointIdentity,
    ) -> Result<Self, Error> {
        Builder::new().connect(host_addr, identity)
    }

    /// Sends `packets` to the Host now.
    ///
    /// # Errors
    ///
    /// - [`Error::Closed`] if the link is closed.
    /// - [`Error::Endpoint`] if no Session is Established yet or it has ended, or if the Host has
    ///   answered that it does not support UMP Data. The
    ///   [`SendError`](tutti_network_midi::session::SendError) says which. An
    ///   [`Event::Nak`] reports the Host's refusal when it arrives (M2-124 sections 5.5 and 6.15).
    /// - [`Error::Socket`] if the socket fails. It wins if the Session is missing too.
    ///
    /// # Examples
    ///
    /// A send before the Host has accepted is refused:
    ///
    /// ```no_run
    /// use tutti_network_midi_udp::Error;
    /// use tutti_network_midi_udp::tutti_ump::Ump;
    /// # fn demo(link: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Client>) {
    /// match link.send(&[Ump::masked([0x2090_3C64, 0, 0, 0])]) {
    ///     Ok(()) => println!("sent"),
    ///     Err(Error::Endpoint(_)) => println!("not accepted yet"),
    ///     Err(error) => println!("{error}"),
    /// }
    /// # }
    /// ```
    pub fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        self.with_endpoint(|client, now| client.send(now, packets))?
            .map_err(Error::Endpoint)
    }

    /// Schedules `packets` to be sent to the Host at `at`, a time of the link's clock.
    ///
    /// The protocol carries no delivery time, so the link's thread keeps the packets until then. A
    /// time that has passed means now. Earlier times go first, and packets for the same time go in
    /// the order given. At most [`scheduled_capacity`](Builder::scheduled_capacity) wait at once.
    ///
    /// Whether the Session takes them is checked only when the time comes. Packets it refuses
    /// then, for either reason [`send`](Self::send) gives, are counted in
    /// [`unsent`](Self::unsent).
    ///
    /// # Errors
    ///
    /// Either error gives back every packet of the call, and none is scheduled:
    ///
    /// - [`TrySendError::Full`] if they would pass the capacity.
    /// - [`TrySendError::Disconnected`] if the link is closed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use tutti_network_midi_udp::tutti_ump::Ump;
    /// use std::time::Duration;
    /// # fn demo(link: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Client>, note_on: Ump) {
    /// // 20 milliseconds from now.
    /// let at = link.now() + Duration::from_millis(20);
    /// if let Err(refused) = link.send_at(at, &[note_on]) {
    ///     eprintln!("not scheduled: {refused}");
    /// }
    /// # }
    /// ```
    pub fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<Vec<Ump>>> {
        self.schedule_send(at, (), packets)
    }

    /// Returns the state of the Session with the Host (M2-124 section 6.1).
    ///
    /// It is [`State::Idle`](session::State::Idle) before the Host answers and after the Session
    /// ends, and [`State::EstablishedSession`](session::State::EstablishedSession) while MIDI can
    /// flow. See [`Client::state`].
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(link: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Client>) {
    /// use tutti_network_midi_udp::tutti_network_midi::session::State;
    ///
    /// if link.state() == State::EstablishedSession {
    ///     println!("the Host accepted");
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn state(&self) -> session::State {
        let locked = self.shared.lock();
        // Nobody runs the endpoint of a failed link: its Bye stays unanswered in there.
        if locked.failed.is_some() {
            return session::State::Idle;
        }
        locked.endpoint.state()
    }

    /// Returns who the Host says it is, or `None` before it has accepted.
    ///
    /// See M2-124 section 6.5 and [`Client::remote`].
    #[must_use]
    pub fn remote(&self) -> Option<EndpointIdentity> {
        let locked = self.shared.lock();
        if locked.failed.is_some() {
            return None;
        }
        locked.endpoint.remote()
    }

    /// Ends the Session with the Host but keeps the link open.
    ///
    /// The link's thread repeats the Bye until the Host answers or the repeat timeout passes. After
    /// this the link cannot send: make a new link to start another Session.
    /// [`close`](Self::close) ends the whole link.
    ///
    /// The reason sent is "User terminated session" (M2-124 section 6.16, Table 27). While the
    /// Invitation is still pending it is "Invitation Canceled" (0x80, section 6.4). See
    /// [`Client::close`].
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if sending fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(link: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Client>) -> Result<(), tutti_network_midi_udp::Error> {
    /// link.close_session()?;
    /// assert!(!link.is_closed());
    /// # Ok(())
    /// # }
    /// ```
    pub fn close_session(&self) -> Result<(), Error> {
        self.with_endpoint(|client, now| {
            client.close(now, bye::Reason::UserTerminatedSession);
        })
    }

    /// Asks the Host to start the numbering of data packets again at both ends.
    ///
    /// Packets already queued are kept. This is M2-124 section 6.11, and wraps
    /// [`Client::session_reset`]. It does nothing without an Established Session.
    ///
    /// `Ok` says only that the call was made. The Host's agreement arrives as an
    /// [`Event::SessionReset`]. A Host that does not support Session Reset answers with a NAK,
    /// which arrives as an [`Event::Nak`]: the Session goes on as it is, and later calls send
    /// nothing until a new Session.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if sending fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(link: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Client>) -> Result<(), tutti_network_midi_udp::Error> {
    /// link.session_reset()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn session_reset(&self) -> Result<(), Error> {
        self.with_endpoint(|client, now| client.session_reset(now))
    }
}

impl NetworkLink<Host> {
    /// Creates a Host that listens on `bind_addr`, introducing itself as `identity`.
    ///
    /// `bind_addr` is anything [`UdpSocket::bind`] takes, such as `"0.0.0.0:5673"`; the first
    /// address that can be bound is used.
    ///
    /// Each Invitation is reported as an [`Event::Invitation`] and waits for you to
    /// [`accept`](Self::accept) or [`reject`](Self::reject) it, so no Client gets in by default. To
    /// admit all, or check a password, use a [`Builder`].
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidInput`] if `bind_addr` yields no address.
    /// - [`Error::Socket`] if the socket cannot be bound.
    /// - [`Error::Thread`] if the thread cannot start.
    ///
    /// # Examples
    ///
    /// Port 0 takes any free port; [`local_addr`](Self::local_addr) says which:
    ///
    /// ```no_run
    /// use tutti_network_midi_udp::NetworkLink;
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Studio", "HOST-1")?;
    /// let host = NetworkLink::host("0.0.0.0:0", identity)?;
    /// println!("listening on port {}", host.local_addr()?.port());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn host(bind_addr: impl ToSocketAddrs, identity: EndpointIdentity) -> Result<Self, Error> {
        Builder::new().host(bind_addr, identity)
    }

    /// Sends `packets` to the Client at `peer` now.
    ///
    /// `peer` is the address an [`Event`] of that Client names.
    ///
    /// # Errors
    ///
    /// - [`Error::Endpoint`] if no Session is Established with `peer`, or if it has answered that
    ///   it does not support UMP Data. The [`SendError`](tutti_network_midi::session::SendError)
    ///   says which. An [`Event::Nak`] reports the refusal when it arrives (M2-124 sections 5.5
    ///   and 6.15).
    /// - [`Error::Closed`] if the link is closed.
    /// - [`Error::Socket`] if the socket fails. It wins if the Session is missing too.
    ///
    /// # Examples
    ///
    /// Play a note on every Client:
    ///
    /// ```no_run
    /// use tutti_network_midi_udp::tutti_ump::Ump;
    /// # fn demo(host: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Host>) -> Result<(), tutti_network_midi_udp::Error> {
    /// for peer in host.sessions() {
    ///     host.send(peer, &[Ump::masked([0x2090_3C64, 0, 0, 0])])?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn send(&self, peer: SocketAddr, packets: &[Ump]) -> Result<(), Error> {
        self.with_endpoint(|host, now| host.send(now, peer, packets))?
            .map_err(Error::Endpoint)
    }

    /// Schedules `packets` to be sent to the Client at `peer` at `at`.
    ///
    /// It works as the Client's `send_at` does: the link's thread keeps the packets until its clock
    /// ([`now`](Self::now)) reaches `at`.
    ///
    /// # Errors
    ///
    /// [`TrySendError::Full`] if they would pass the
    /// [`scheduled_capacity`](Builder::scheduled_capacity), and [`TrySendError::Disconnected`] if
    /// the link is closed. Both give back every packet, and none is scheduled.
    pub fn send_at(
        &self,
        at: Instant,
        peer: SocketAddr,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        self.schedule_send(at, peer, packets)
    }

    /// Accepts the Invitation of the Client at `peer`.
    ///
    /// The Invitation was reported as an [`Event::Invitation`]. If there is none from `peer`,
    /// nothing happens.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if sending fails.
    ///
    /// # Examples
    ///
    /// See the [crate's Host example](crate#being-the-host).
    pub fn accept(&self, peer: SocketAddr) -> Result<(), Error> {
        self.with_endpoint(|host, now| host.accept(now, peer))
    }

    /// Declines the Invitation of the Client at `peer`.
    ///
    /// If there is none from `peer`, nothing happens.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if sending fails.
    ///
    /// # Examples
    ///
    /// Admit only one device, by the name it gives:
    ///
    /// ```no_run
    /// use tutti_network_midi_udp::tutti_network_midi::Event;
    /// # fn demo(host: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Host>) -> Result<(), tutti_network_midi_udp::Error> {
    /// while let Some(arrival) = host.next_event() {
    ///     if let Event::Invitation { peer, remote } = arrival.event {
    ///         // The name is whatever the Client says it is: it proves nothing.
    ///         if remote.endpoint_name().as_str() == "Laptop" {
    ///             host.accept(peer)?;
    ///         } else {
    ///             host.reject(peer)?;
    ///         }
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn reject(&self, peer: SocketAddr) -> Result<(), Error> {
        self.with_endpoint(|host, now| host.reject(now, peer))
    }

    /// Ends the Session with the Client at `peer`.
    ///
    /// The link's thread repeats the Bye until the Client answers or the repeat timeout passes. The
    /// reason sent is "User terminated session" (M2-124 section 6.16, Table 27). If there is no
    /// such Session, nothing happens.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if sending fails.
    ///
    /// # Examples
    ///
    /// Send every Client away, and keep listening:
    ///
    /// ```no_run
    /// # fn demo(host: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Host>) -> Result<(), tutti_network_midi_udp::Error> {
    /// for peer in host.sessions() {
    ///     host.close_session(peer)?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn close_session(&self, peer: SocketAddr) -> Result<(), Error> {
        self.with_endpoint(|host, now| host.close(now, peer, bye::Reason::UserTerminatedSession))
    }

    /// Returns the state of the Session with the Client at `peer` (M2-124 section 6.1).
    ///
    /// It is `Idle` for a peer the Host has no Session with. See [`Host::state`].
    ///
    /// # Examples
    ///
    /// See [`sessions`](Self::sessions) for an example.
    #[must_use]
    pub fn state(&self, peer: SocketAddr) -> session::State {
        let locked = self.shared.lock();
        // Nobody runs the endpoint of a failed link: its Byes stay unanswered in there.
        if locked.failed.is_some() {
            return session::State::Idle;
        }
        locked.endpoint.state(peer)
    }

    /// Returns how many Clients have a Session, an open Invitation or an unfinished authentication.
    ///
    /// See [`Host::session_count`].
    #[must_use]
    pub fn session_count(&self) -> usize {
        let locked = self.shared.lock();
        if locked.failed.is_some() {
            return 0;
        }
        locked.endpoint.session_count()
    }

    /// Returns the address of every Client with a Session, in no particular order.
    ///
    /// Clients whose Invitation still waits for an answer are included. See [`Host::sessions`].
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(host: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Host>) {
    /// for peer in host.sessions() {
    ///     println!("{peer}: {:?}", host.state(peer));
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn sessions(&self) -> Vec<SocketAddr> {
        let locked = self.shared.lock();
        if locked.failed.is_some() {
            return Vec::new();
        }
        locked.endpoint.sessions().collect()
    }

    /// Asks the Client at `peer` to start the numbering of data packets again at both ends.
    ///
    /// This is M2-124 section 6.11; see [`Host::session_reset`]. It does nothing without an
    /// Established Session with `peer`.
    ///
    /// `Ok` says only that the call was made. The Client's agreement arrives as an
    /// [`Event::SessionReset`]. A Client that does not support Session Reset answers with a NAK,
    /// which arrives as an [`Event::Nak`]: the Session goes on as it is, and later calls send
    /// nothing until a new Session.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if sending fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(host: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Host>) -> Result<(), tutti_network_midi_udp::Error> {
    /// for peer in host.sessions() {
    ///     host.session_reset(peer)?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn session_reset(&self, peer: SocketAddr) -> Result<(), Error> {
        self.with_endpoint(|host, now| host.session_reset(now, peer))
    }
}

impl<E: Role> NetworkLink<E> {
    /// Creates a link over `socket`, which is the one source address the peer sees: a Host's
    /// listening port or a Client's own. `clock` is the link's origin. No thread runs until
    /// [`start`](Self::start).
    fn with_socket(socket: UdpSocket, clock: Clock, endpoint: E, settings: Settings) -> Self {
        let shared = Arc::new(Shared {
            socket,
            clock,
            waits: settings.waits,
            locked: Mutex::new(Locked::new(endpoint, settings.scheduled_capacity)),
            tx: Mutex::new(Vec::new()),
            notify: settings.notify,
        });
        Self {
            shared,
            thread: Mutex::new(None),
        }
    }

    /// Schedules `packets` for `at` and wakes the thread if that is now the earliest thing it waits
    /// for.
    fn schedule_send(
        &self,
        at: Instant,
        peer: E::Peer,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        let mut locked = self.shared.lock();
        if locked.closed {
            return Err(TrySendError::Disconnected(packets.to_vec()));
        }
        let before = locked.deadline();
        locked
            .scheduled
            .push(at, peer, packets)
            .map_err(TrySendError::Full)?;
        let earlier = has_moved_earlier(before, locked.deadline());
        drop(locked);
        if earlier {
            self.shared.wake_thread();
        }
        Ok(())
    }

    /// Returns the address the socket is bound to.
    ///
    /// Use it to find the port after binding port 0; see [`host`](NetworkLink::host).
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
    /// `f` runs while the link's lock is taken; calling another method of this link from inside
    /// `f` deadlocks. The UDP packets are sent after the lock is given up
    /// ([`Shared::exchange`](state::Shared::exchange)).
    fn with_endpoint<R>(&self, call: impl FnOnce(&mut E, Instant) -> R) -> Result<R, Error> {
        let (turn, sent) = self.shared.exchange(
            |locked| {
                if locked.closed {
                    return Err(Error::Closed);
                }
                let before = locked.deadline();
                let now = self.shared.clock.now();
                let result = call(&mut locked.endpoint, now);
                Ok((result, has_moved_earlier(before, locked.deadline())))
            },
            |t| self.shared.send_datagram(t),
        );
        let (result, earlier) = turn?;
        if earlier {
            self.shared.wake_thread();
        }
        sent.map(|()| result).map_err(Error::socket)
    }

    /// Removes and returns the oldest unread event and its time, or `None` if there is none.
    ///
    /// It does not wait. Call it when the [`Builder::notify`] function fires, or when it suits you.
    /// A Host's link returns the events of all its Clients, each naming its peer. A Client's
    /// reports [`Event::Established`] when the Host accepts; [`Event`] lists the rest.
    ///
    /// The time is one of [`now`](Self::now), taken when the event was queued; times never go
    /// backward on one link. At most [`event_capacity`](Builder::event_capacity) events are kept,
    /// and the rest are counted in [`losses`](Self::losses).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(link: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Host>) {
    /// while let Some(arrival) = link.next_event() {
    ///     println!("{:?} at {} us", arrival.event, arrival.queued_at.as_micros());
    /// }
    /// # }
    /// ```
    pub fn next_event(&self) -> Option<Arrival> {
        self.shared.lock().endpoint.next_event()
    }

    /// Returns the current time of the link's clock.
    ///
    /// [`send_at`](NetworkLink::send_at) takes such a time, and each [`Arrival`] is stamped with
    /// one.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.shared.clock.now()
    }

    /// Returns how many packets are waiting for their [`send_at`](NetworkLink::send_at) time.
    #[must_use]
    pub fn scheduled(&self) -> usize {
        self.shared.lock().scheduled.len()
    }

    /// Returns what was lost, as [`Client::losses`] and [`Host::losses`] count it.
    ///
    /// - [`Losses::lost`] counts new events refused because the event queue was full, UMP Data
    ///   Commands given up as lost on the network (an [`Event::UmpDataLost`] reports each gap),
    ///   and a Bye or NAK whose text was partly unreadable (the command still acts).
    /// - [`Losses::evicted`] counts queued events discarded to make room;
    ///   [`event_capacity`](Builder::event_capacity) says which happens.
    /// - [`Losses::refused`] counts, on a Host, logins not checked because their address was
    ///   made to wait after wrong ones ([`auth_failure_delay`](Builder::auth_failure_delay)): a
    ///   count that keeps rising is a sign that someone is guessing. It also counts, on either
    ///   role, a UDP packet longer than
    ///   [`MAX_RECEIVED_PACKET_SIZE`](tutti_network_midi::udp_payload::MAX_RECEIVED_PACKET_SIZE),
    ///   which is not read.
    ///
    /// The counts only grow.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.shared.lock().losses()
    }

    /// Returns how many UDP packets were not sent.
    ///
    /// The system refused them because the destination could not be reached (host or network
    /// unreachable, port closed, unusable address), or they were dropped after the socket failed.
    /// One UDP packet can carry several MIDI packets. The count only grows.
    ///
    /// # Platform-specific behavior
    ///
    /// Which of these a system reports, and on which send, is the system's choice, so the count can
    /// differ between systems for the same network.
    #[must_use]
    pub fn refused_sends(&self) -> Losses {
        self.shared.lock().refused
    }

    /// Returns how many packets given to [`send_at`](NetworkLink::send_at) were discarded.
    ///
    /// When their time came there was no Session, or the peer had answered that it does not
    /// support UMP Data; or the link ended first.
    #[must_use]
    pub fn unsent(&self) -> Losses {
        self.shared.lock().unsent
    }

    /// Returns `true` once the link is closed.
    ///
    /// [`close`](Self::close) closes it, and so does a failure of its thread
    /// ([`error`](Self::error)). A closed link ignores packets from peers it has no Session with,
    /// except a Bye or a Ping, which it answers.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.shared.lock().closed
    }

    /// Returns the error that ended the link, or `None` if none did.
    ///
    /// It is `None` while the link runs, and after a clean [`close`](Self::close). The error is
    /// [`Error::Socket`] if the socket failed, or [`Error::Panicked`] if the thread or the
    /// [`Builder::notify`] function panicked. The function is called when it happens.
    ///
    /// # Examples
    ///
    /// Print the error and its causes:
    ///
    /// ```no_run
    /// use std::error::Error as _;
    /// # fn demo(link: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Client>) {
    /// if let Some(error) = link.error() {
    ///     eprintln!("the link ended: {error}");
    ///     let mut cause = error.source();
    ///     while let Some(e) = cause {
    ///         eprintln!("  caused by: {e}");
    ///         cause = e.source();
    ///     }
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.shared.lock().failed.clone()
    }

    /// Ends every Session politely and shuts the link down.
    ///
    /// It sends each peer a Bye (reason Power Down, or "Invitation Canceled" for a pending
    /// Invitation). It repeats the Bye until the peer answers or
    /// [`repeat_timeout`](Builder::repeat_timeout) passes, then stops and joins the thread. The
    /// repeats are what M2-124 section 6.16 recommends for a Bye: send it again until it is
    /// answered or the sender gives up.
    ///
    /// Afterwards, calls that talk to a peer return [`Error::Closed`], and
    /// [`next_event`](Self::next_event) still returns what was queued. Closing again does nothing,
    /// and a second call at the same moment waits for the same end. Called from the
    /// [`Builder::notify`] function it does not wait, since the thread cannot wait for itself.
    ///
    /// Dropping the link [does not do this](Self#closing-and-dropping).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(link: &tutti_network_midi_udp::NetworkLink<tutti_network_midi_udp::tutti_network_midi::Client>) {
    /// link.close();
    /// assert!(link.is_closed());
    /// # }
    /// ```
    pub fn close(&self) {
        self.end(Ending::AwaitByeReplies);
    }

    /// Sends the Byes if the link is still open, then stops the thread and joins it, as `ending`
    /// says.
    fn end(&self, ending: Ending) {
        let abandon = ending == Ending::Abandon;
        // Nobody is left to tell of a Bye that cannot be sent.
        let (newly, _) = self.shared.exchange(
            |locked| {
                let newly = !locked.closed;
                if newly {
                    locked.closed = true;
                    let now = self.shared.clock.now();
                    locked.endpoint.power_down(now);
                }
                if abandon {
                    locked.abandoned = true;
                }
                newly
            },
            |t| self.shared.send_datagram(t),
        );
        if newly || abandon {
            self.shared.wake_thread();
        }
        // On the link's own thread (the hook) there is nothing to wait for but itself.
        if self.shared.lock().thread == Some(std::thread::current().id()) {
            return;
        }
        // The lock stays taken across the join, so a second call waits for the same end.
        let mut thread = self.thread.lock();
        if let Some(handle) = thread.take() {
            join_unless_current(handle);
        }
    }
}

impl<E: Role> Drop for NetworkLink<E> {
    /// Sends each Bye once, stops the thread and joins it, without waiting for a Bye Reply, as
    /// dropping a `TcpStream` does not linger. The join is prompt. A peer that misses the one
    /// Bye ends the Session by its own timeout; use [`close`](NetworkLink::close) to repeat the
    /// Bye until it is answered.
    fn drop(&mut self) {
        self.end(Ending::Abandon);
    }
}

#[cfg(test)]
mod tests;
