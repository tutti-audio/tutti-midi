//! What a link and its thread share: the lock's contents, the socket, the clock and the waits.

use std::io;
use std::net::UdpSocket;
use std::sync::MutexGuard;
use std::time::Duration;
use tutti_rt_lock::Mutex;
use tutti_ump::Instant;
use tutti_units::Losses;

use super::Notify;
use crate::{Error, Role};
use std::net::SocketAddr;
use tutti_midi_time::{Clock, Schedule};
use tutti_network_midi::Transmit;

/// What the lock guards: the endpoint, which queues its events with their times, the packets
/// `send_at` waits to send, the counts of what was lost, whether the link was closed and what ended
/// its thread.
pub(super) struct Locked<E> {
    pub(super) endpoint: E,
    /// The UMP packets of `send_at` waiting for their time.
    pub(super) scheduled: Schedule<Option<SocketAddr>>,
    /// UDP packets dropped because the OS refused them for their destination.
    pub(super) refused: Losses,
    /// UMP packets of `send_at` the endpoint refused when their time came.
    pub(super) unsent: Losses,
    /// Set by `close`, or by the thread when it fails: the thread returns once the endpoint
    /// has no Session.
    pub(super) closed: bool,
    /// The error that ended the thread.
    pub(super) failed: Option<Error>,
    /// Set by `Drop`: the thread ends without waiting for Bye Replies.
    pub(super) abandoned: bool,
    /// The thread's id, set by the thread when it starts: a call made on it (from the
    /// [`Builder::notify`](crate::Builder::notify) hook) must not wait for it.
    pub(super) thread: Option<std::thread::ThreadId>,
}

/// The most and the least the thread waits for a UDP packet in one read.
#[derive(Clone, Copy, Debug)]
pub(super) struct Waits {
    pub(super) max: Duration,
    pub(super) min: Duration,
}

impl<E: Role> Locked<E> {
    pub(super) fn new(endpoint: E, scheduled_capacity: usize) -> Self {
        Self {
            endpoint,
            scheduled: Schedule::new(scheduled_capacity),
            refused: Losses::ZERO,
            unsent: Losses::ZERO,
            closed: false,
            failed: None,
            abandoned: false,
            thread: None,
        }
    }

    /// Drops the packets of `send_at` that are still scheduled, counting them in `unsent`: the
    /// thread has ended, so they are never sent.
    pub(super) fn discard_scheduled(&mut self) {
        let left = self.scheduled.clear();
        self.unsent += Losses::lost(u64::try_from(left).unwrap_or(u64::MAX));
    }

    /// What was lost: the endpoint's count, which includes its event queue's.
    pub(super) fn losses(&self) -> Losses {
        self.endpoint.losses()
    }

    /// The earliest time the thread has work at: the endpoint's deadline or the time of the
    /// earliest scheduled packets.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.endpoint
            .deadline()
            .into_iter()
            .chain(self.scheduled.deadline())
            .min()
    }

    /// Lets time pass to `now`: runs the endpoint's timers, then hands it the scheduled packets
    /// whose time has come, earliest first. A scheduled send the endpoint refuses is counted in
    /// `unsent`. Returns whether a timer was due, which can queue an event.
    pub(super) fn handle_due(&mut self, now: Instant) -> bool {
        let fired = self.endpoint.deadline().is_some_and(|due| due <= now);
        self.endpoint.on_timeout(now);
        while let Some(entry) = self.scheduled.take_due(now) {
            if self
                .endpoint
                .send_packets(now, entry.tag, &entry.packets)
                .is_err()
            {
                self.unsent += Losses::lost(u64::try_from(entry.packets.len()).unwrap_or(u64::MAX));
            }
        }
        fired
    }
}

/// Sends the UDP packets of `queued`, in order, through `send`. A UDP packet the OS refuses for its
/// own destination is dropped and counted ([`is_per_destination`]); the rest still go. Returns the
/// count of those dropped, and the first error that is the socket's, not a destination's: the UDP
/// packets after it are discarded, and counted too.
fn send_all(
    queued: impl Iterator<Item = Transmit>,
    mut send: impl FnMut(&Transmit) -> io::Result<()>,
) -> (Losses, io::Result<()>) {
    let mut refused = Losses::ZERO;
    let mut sent = Ok(());
    for transmit in queued {
        if sent.is_err() {
            refused += Losses::lost(1);
            continue;
        }
        match send(&transmit) {
            Ok(()) => {}
            Err(e) if is_per_destination(e.kind()) => refused += Losses::lost(1),
            Err(e) => sent = Err(e),
        }
    }
    (refused, sent)
}

/// Whether a send error is its destination's rather than the socket's: the peer's host or
/// network cannot be reached, the network is down for now, its port refuses, or its address
/// cannot be used. UDP drops such a UDP packet and the link carries on; any other kind (a
/// permission, a closed descriptor, a buffer) is the socket's.
pub(super) const fn is_per_destination(kind: io::ErrorKind) -> bool {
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
pub(super) fn has_moved_earlier(before: Option<Instant>, after: Option<Instant>) -> bool {
    match (before, after) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(before), Some(after)) => after < before,
    }
}

/// What the link and its thread share.
pub(super) struct Shared<E> {
    pub(super) socket: UdpSocket,
    pub(super) clock: Clock,
    pub(super) waits: Waits,
    pub(super) locked: Mutex<Locked<E>>,
    /// Taken by whoever has the endpoint queue UDP packets, until they are sent, so they reach the
    /// socket in the order they were queued. It is taken before `locked`, never while `locked` is.
    /// Inside it is the room for the packets on their way from the endpoint to the socket.
    pub(super) tx: Mutex<Vec<Transmit>>,
    pub(super) notify: Option<Notify>,
}

impl<E: Role> Shared<E> {
    /// Calls `turn` with the lock taken, takes the UDP packets the endpoint queued, and sends them
    /// through `send` with the lock given up, so nothing that reads the link waits for the socket.
    /// Calls from several threads send in the order they took `tx`.
    ///
    /// Returns what `turn` returned and the first error of the socket ([`send_all`]).
    pub(super) fn exchange<R>(
        &self,
        turn: impl FnOnce(&mut Locked<E>) -> R,
        send: impl FnMut(&Transmit) -> io::Result<()>,
    ) -> (R, io::Result<()>) {
        let mut queued = self.tx.lock();
        let mut locked = self.lock();
        let result = turn(&mut locked);
        queued.extend(std::iter::from_fn(|| locked.endpoint.next_transmit()));
        drop(locked);
        let (refused, sent) = send_all(queued.drain(..), send);
        if refused != Losses::ZERO {
            self.lock().refused += refused;
        }
        (result, sent)
    }

    /// Sends one UDP packet on the link's socket.
    pub(super) fn send_datagram(&self, transmit: &Transmit) -> io::Result<()> {
        self.socket
            .send_to(&transmit.udp_packet, transmit.destination)
            .map(drop)
    }
}

impl<E> Shared<E> {
    /// The guard of the lock; `tutti_rt_lock` answers it whether or not a panicking holder
    /// poisoned it, and every holder leaves the endpoint consistent where it can panic (the
    /// endpoint's own calls).
    pub(super) fn lock(&self) -> MutexGuard<'_, Locked<E>> {
        self.locked.lock()
    }

    /// Calls the application's hook, if any. Never called with the lock taken, so the hook may
    /// call the link.
    pub(super) fn notify(&self) {
        if let Some(Notify(notify)) = &self.notify {
            notify();
        }
    }
}

/// One end of a Network MIDI 2.0 connection over a UDP socket.
/// The settings a link takes besides its endpoint and socket.
pub(super) struct Settings {
    pub(super) waits: Waits,
    pub(super) scheduled_capacity: usize,
    pub(super) notify: Option<Notify>,
}
