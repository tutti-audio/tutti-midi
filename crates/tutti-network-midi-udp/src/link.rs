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

/// One end of a Network MIDI 2.0 connection over a UDP socket.
///
/// [`NetworkLink::connect`] makes a Client and [`NetworkLink::host`] a Host, each with the
/// defaults of a [`Builder`]; use the builder to choose a setting before the link exists. Each
/// returns the link. The link starts one thread, named `tutti-network-midi-udp`, that reads the
/// socket and runs the Session timers, and owns it: [`close`](Self::close), and dropping the
/// link, stop it and join it.
///
/// With the link you send MIDI ([`send`](NetworkLink::send), [`send_at`](Self::send_at)), end
/// Sessions ([`close`](Self::close)), read what happens ([`next_event`](Self::next_event):
/// Sessions opening and closing, and MIDI arriving) and read the counts of what was lost.
/// [`Builder::notify`] sets a hook that says an event may be waiting, so the application need
/// not poll `next_event`.
///
/// If events arrive faster than you read them, the endpoint's queue of
/// [`event_capacity`](Builder::event_capacity) events drops the excess as that setting says and
/// counts it in [`losses`](Self::losses).
///
/// The thread asks the operating system for the highest priority it will give; if the system
/// refuses, the thread keeps its normal priority. If its socket reports an error or it panics, the
/// link is closed and the [`Builder::notify`] hook is called; [`error`](Self::error) then returns
/// [`Error::Socket`] or [`Error::Panicked`].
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
/// A Client that waits for the Host to accept, sends a note and closes:
///
/// ```no_run
/// use tutti_network_midi::{EndpointIdentity, Event};
/// use tutti_network_midi_udp::NetworkLink;
/// use tutti_ump::midi1::{MidiChannel, channel_voice::NoteNumber};
/// use tutti_ump::midi2::{ChannelVoice, Velocity};
/// use tutti_ump::{Message, Ump};
///
/// let link = NetworkLink::connect("192.168.1.20:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
/// while !link.next_event().is_some_and(|arrival| matches!(arrival.event, Event::Established { .. })) {
///     std::thread::yield_now();
/// }
/// let note_on: Ump = Message::midi2(
///     MidiChannel::new(0).unwrap(),
///     ChannelVoice::note_on(NoteNumber::new(60).unwrap(), Velocity::new(0xC000)),
/// )
/// .into();
/// link.send(&[note_on])?;
/// link.close();
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// See the [crate root](crate) for a Host and for waiting on the notify hook.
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
    /// Creates a Client link that invites the Host at `host_addr` as `identity`, and sends the
    /// Invitation. `host_addr` is anything [`UdpSocket::connect`] takes, such as
    /// `"192.168.1.20:5673"`; the first address it resolves to is the Host's.
    ///
    /// The link binds a UDP socket to an ephemeral port of the address family of `host_addr`,
    /// which is the address the Host sees. It counts time from its own origin, which it takes
    /// here. Every other setting is the default of a [`Builder`]; use [`Builder::connect`] to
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
    /// [`Error::Closed`] if the link is closed. [`Error::Endpoint`] if the link is open but no
    /// Session is Established. [`Error::Socket`] if sending on the socket fails; if the Session is
    /// missing and the socket also fails, the socket's error is returned.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use tutti_network_midi_udp::NetworkLink;
    /// use tutti_ump::midi1::{MidiChannel, channel_voice::NoteNumber};
    /// use tutti_ump::midi2::{ChannelVoice, Velocity};
    /// use tutti_ump::{Message, Ump};
    /// # fn demo(link: NetworkLink<tutti_network_midi::Client>) -> Result<(), tutti_network_midi_udp::Error> {
    /// let note_on: Ump = Message::midi2(
    ///     MidiChannel::new(0).unwrap(),
    ///     ChannelVoice::note_on(NoteNumber::new(60).unwrap(), Velocity::new(0xC000)),
    /// )
    /// .into();
    /// link.send(&[note_on])?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        self.with_endpoint(|client, now| client.send(now, packets))?
            .map_err(Error::Endpoint)
    }

    /// Sends `packets` to the Host when the link's clock ([`now`](Self::now)) reaches `at`. The
    /// protocol carries no delivery time, so the link's thread keeps the packets until `at`; if
    /// `at` has passed they are sent at once. Packets for the same time are sent in the order
    /// given, and earlier times first.
    ///
    /// Scheduled packets are counted by [`scheduled`](Self::scheduled), at most
    /// [`scheduled_capacity`](Builder::scheduled_capacity) at once. Whether a Session is
    /// established is known only when `at` comes: packets the Client refuses then are discarded
    /// and counted in [`unsent`](Self::unsent).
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
        self.schedule_send(at, None, packets)
    }

    /// Returns the state of the Session with the Host (M2-124 section 6.1):
    /// [`State::Idle`](session::State::Idle) before the Host answers the Invitation and after the
    /// Session ends, and [`State::EstablishedSession`](session::State::EstablishedSession) while
    /// MIDI can flow. See [`Client::state`].
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(link: tutti_network_midi_udp::NetworkLink<tutti_network_midi::Client>) {
    /// use tutti_network_midi::session::State;
    /// if link.state() == State::EstablishedSession {
    ///     println!("the Host accepted");
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn state(&self) -> session::State {
        self.shared.lock().endpoint.state()
    }

    /// Returns who the Host says it is, once it has accepted the Invitation (M2-124 section
    /// 6.5), or `None` before that. See [`Client::remote`].
    #[must_use]
    pub fn remote(&self) -> Option<EndpointIdentity> {
        self.shared.lock().endpoint.remote()
    }

    /// Ends the Session with a Bye command whose reason is "User terminated session" (M2-124
    /// section 6.16, Table 27) and keeps the link open: its thread repeats the Bye until the Host
    /// answers or the repeat timeout passes. After this the link cannot send; make a new link to
    /// start another Session. While the Invitation is still pending the reason is "Invitation
    /// Canceled" (0x80), which section 6.4 gives for a Client that gives up an Invitation.
    /// [`close`](Self::close) is the end of the whole link, with the reason Power Down. See
    /// [`Client::close`].
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if the socket failed to
    /// send.
    pub fn close_session(&self) -> Result<(), Error> {
        self.with_endpoint(|client, now| {
            client.close(now, bye::Reason::UserTerminatedSession);
        })
    }

    /// Asks the Host to restart the numbering of UMP Data Commands at both ends (M2-124
    /// section 6.11). UMP already queued is kept. It wraps [`Client::session_reset`].
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if the socket failed to
    /// send.
    pub fn session_reset(&self) -> Result<(), Error> {
        self.with_endpoint(|client, now| client.session_reset(now))
    }
}

impl NetworkLink<Host> {
    /// Creates a Host link that listens on `bind_addr` as `identity`. `bind_addr` is anything
    /// [`UdpSocket::bind`] takes, such as `"0.0.0.0:5673"`; the link binds the first address it
    /// yields that can be bound.
    ///
    /// Every Invitation is reported as an [`Event::Invitation`] that waits for the application:
    /// answer it with [`accept`](Self::accept) or [`reject`](Self::reject). A Host that
    /// admits every Client, or checks a password, is a [`Builder`] with
    /// [`admit_all`](Builder::admit_all), [`shared_secret`](Builder::shared_secret) or
    /// [`users`](Builder::users); this default leaves each decision to the application.
    /// The nonces of authentication come from the operating system ([`OsNonceSource`]). Every
    /// other setting is the default of a [`Builder`]; use [`Builder::host`] to choose one.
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
        self.with_endpoint(|host, now| host.send(now, peer, packets))?
            .map_err(Error::Endpoint)
    }

    /// Like the Client's `send_at`, but to the Client at `peer`: sends `packets` when the link's
    /// clock ([`now`](Self::now)) reaches `at`. The thread keeps them until then; if `at` has passed
    /// they are sent at once.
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
        self.schedule_send(at, Some(peer), packets)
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
        self.with_endpoint(|host, now| host.accept(now, peer))
    }

    /// Declines the Invitation of the Client at `peer`, which was reported as an
    /// [`Event::Invitation`]. Nothing happens if there is no such Invitation.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if the socket failed to
    /// send.
    pub fn reject(&self, peer: SocketAddr) -> Result<(), Error> {
        self.with_endpoint(|host, now| host.reject(now, peer))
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
        self.with_endpoint(|host, now| host.close(now, peer, bye::Reason::UserTerminatedSession))
    }

    /// Returns the Session State with respect to the Client at `peer` (M2-124 section 6.1);
    /// `Idle` for a peer the Host has no Session with. See [`Host::state`].
    #[must_use]
    pub fn state(&self, peer: SocketAddr) -> session::State {
        self.shared.lock().endpoint.state(peer)
    }

    /// Returns how many Clients the Host has a Session, an open Invitation or a pending
    /// authentication with. See [`Host::session_count`].
    #[must_use]
    pub fn session_count(&self) -> usize {
        self.shared.lock().endpoint.session_count()
    }

    /// Returns the address of each Client the Host has a Session with, an Invitation still
    /// waiting for an answer included, in no particular order. See [`Host::sessions`].
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(host: tutti_network_midi_udp::NetworkLink<tutti_network_midi::Host>) {
    /// for peer in host.sessions() {
    ///     println!("{peer}: {:?}", host.state(peer));
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn sessions(&self) -> Vec<SocketAddr> {
        self.shared.lock().endpoint.sessions().collect()
    }

    /// Asks the Client at `peer` to restart the numbering of UMP Data Commands at both ends
    /// (M2-124 section 6.11). Nothing happens if there is no such Session. See
    /// [`Host::session_reset`].
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the link is closed, and [`Error::Socket`] if the socket failed to
    /// send.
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
        peer: Option<SocketAddr>,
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

    /// Returns the address the socket is bound to. Use it to find the port when you bound port 0.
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

    /// Removes and returns the oldest event the link has not yet read, with the time it was
    /// received, or `None` if there is none.
    ///
    /// It does not wait; call it when the [`Builder::notify`] hook fires or on your own schedule.
    /// It briefly takes the lock that the link's thread and [`send`](NetworkLink::send) also take;
    /// neither keeps it while it sends on the socket.
    ///
    /// A Host's link returns the events of all its Clients; each names its peer. A Client's link
    /// reports [`Event::Established`] when the Host accepts; see [`Event`] for the rest. The time
    /// is the reading of [`now`](Self::now) that the call or the thread's turn that made the
    /// endpoint raise the event took, and the times of the events of one link never go
    /// backwards. At most [`event_capacity`](Builder::event_capacity) events are kept; see
    /// [`losses`](Self::losses).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use tutti_network_midi_udp::NetworkLink;
    /// # fn demo(link: NetworkLink<tutti_network_midi::Host>) {
    /// while let Some(arrival) = link.next_event() {
    ///     println!("{:?} at {} us", arrival.event, arrival.queued_at.as_micros());
    /// }
    /// # }
    /// ```
    pub fn next_event(&self) -> Option<Arrival> {
        self.shared.lock().endpoint.next_event()
    }

    /// Returns the current time as an [`Instant`] counted from this link's origin, the same clock
    /// that stamps an [`Arrival`] and that [`send_at`](NetworkLink::send_at) takes.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.shared.clock.now()
    }

    /// Returns how many UMP packets [`send_at`](NetworkLink::send_at) keeps for their time.
    #[must_use]
    pub fn scheduled(&self) -> usize {
        self.shared.lock().scheduled.len()
    }

    /// Returns how many events were dropped because the event queue was full when they arrived:
    /// [`Losses::lost`] counts new events that were refused and [`Losses::evicted`] counts queued
    /// events that were discarded to make room (see [`event_capacity`](Builder::event_capacity)
    /// for which). The count only grows.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.shared.lock().losses()
    }

    /// Returns how many UDP packets were not sent: the operating system refused them because the
    /// destination is unreachable (host or network unreachable, port closed, or unusable address),
    /// or they were discarded after the socket failed. One UDP packet can carry several UMP
    /// packets, so this is not a count of events. The count only grows.
    #[must_use]
    pub fn refused_sends(&self) -> Losses {
        self.shared.lock().refused
    }

    /// Returns how many UMP packets scheduled with [`send_at`](NetworkLink::send_at) were
    /// discarded: no Session was established when their time came, or the link ended before it.
    #[must_use]
    pub fn unsent(&self) -> Losses {
        self.shared.lock().unsent
    }

    /// Returns whether the link is closed. Three things close it: [`close`](Self::close) was
    /// called, the thread ended on an error of the socket, or the thread panicked
    /// ([`error`](Self::error) says which of the last two). A closed link ignores UDP packets from
    /// a peer it has no Session with, except a Bye or a Ping, which it answers.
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

    /// Ends all Sessions politely and shuts the link down. It tells each peer the Session is over
    /// (a Bye command, reason Power Down; "Invitation Canceled" for an Invitation still pending),
    /// repeats that until the peer confirms (a Bye Reply) or the
    /// [`repeat_timeout`](Builder::repeat_timeout) passes, then stops the link's thread and joins
    /// it. M2-124 section 6.16 says a Bye "should be sent repeatedly until a Bye Reply Command is
    /// received, or until a timeout occurs".
    ///
    /// After `close`, [`send`](Self::send) and the other calls that talk to a peer return
    /// [`Error::Closed`], and [`next_event`](Self::next_event) still returns what was queued.
    /// Closing a link that is already closed does nothing; a second call at the same time waits
    /// for the same end as the first. Called from the [`Builder::notify`] hook it does not wait,
    /// since the thread cannot wait for itself.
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
