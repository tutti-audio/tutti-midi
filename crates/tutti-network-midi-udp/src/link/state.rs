//! What a link and its thread share: the lock's contents, the socket, the clock and the waits.

use std::io;
use std::net::UdpSocket;
use std::sync::MutexGuard;
use std::time::Duration;
use tutti_rt_lock::Mutex;
use tutti_ump::Instant;
use tutti_units::Losses;

use super::arrival::rank;
use super::schedule::Schedule;
use super::{Arrival, Clock, Notify};
use crate::queue::Queue;
use crate::{Error, Role};
use tutti_network_midi::Transmit;

/// What the lock guards: the endpoint, the events it raised and the time of each, the packets
/// `send_at` waits to send, the counts of what was lost, whether the link was closed and what ended its
/// thread.
pub(super) struct Locked<E> {
    pub(super) endpoint: E,
    /// The events taken from the endpoint and not yet read, oldest first, each with the time it
    /// was taken: the link's one bounded queue, of `event_capacity` entries.
    pub(super) arrivals: Queue<Arrival>,
    /// The UMP packets of `send_at` waiting for their time.
    pub(super) scheduled: Schedule,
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
    pub(super) fn new(endpoint: E, scheduled_capacity: usize, event_capacity: usize) -> Self {
        Self {
            endpoint,
            arrivals: Queue::new(event_capacity),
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
        let left = self.scheduled.discard();
        self.unsent += Losses::lost(u64::try_from(left).unwrap_or(u64::MAX));
    }

    /// Moves every event the endpoint has queued into `arrivals`, each stamped `now`, which is the
    /// reading of the clock the caller took under the lock. Called after every call that can make
    /// the endpoint raise an event, so the endpoint's own queue is empty between calls and each
    /// event carries the time it was read. A full `arrivals` evicts or drops as
    /// [`Queue::push`] says, by the [`rank`] of each event.
    pub(super) fn collect(&mut self, now: Instant) {
        while let Some(event) = self.endpoint.next_event() {
            self.arrivals
                .push(Arrival { event, at: now }, |queued| rank(&queued.event));
        }
    }

    /// What was lost: the endpoint's count (its own queue, in a burst past the capacity within one
    /// call) and this link's queue's.
    pub(super) fn losses(&self) -> Losses {
        self.endpoint.losses() + self.arrivals.lost()
    }

    /// The earliest time the thread has work at: the endpoint's deadline or the time of the
    /// earliest scheduled packets.
    pub(super) fn due(&self) -> Option<Instant> {
        match (self.endpoint.deadline(), self.scheduled.next_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Lets time pass to `now`: runs the endpoint's timers, then hands it the scheduled packets whose
    /// time has come, earliest first. A scheduled send the endpoint refuses is counted in `unsent`.
    /// Returns whether a timer was due, which can queue an event.
    pub(super) fn turn(&mut self, now: Instant) -> bool {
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
    /// discarded, and counted in `refused`.
    pub(super) fn send_all(
        &mut self,
        mut send: impl FnMut(&Transmit) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut sent = Ok(());
        while let Some(transmit) = self.endpoint.next_transmit() {
            if sent.is_err() {
                self.refused += Losses::lost(1);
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
pub(super) fn moved_earlier(before: Option<Instant>, after: Option<Instant>) -> bool {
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
    pub(super) notify: Option<Notify>,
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
    pub(super) event_capacity: usize,
    pub(super) notify: Option<Notify>,
}
