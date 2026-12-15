//! Watching the sequencer for ports that come and go.
//!
//! The kernel's `System:Announce` port sends an event whenever a client or port starts, exits or
//! changes. The thread's watch client is subscribed to it. On an event the thread lists the ports
//! again and reports the difference; a burst of events is one listing.
//!
//! What the events add is which handle the kernel gave to a *new* client. The kernel frees a
//! client number and posts every `PORT_EXIT` of the old owner under one lock before the number
//! can be taken again (`seq_free_client1`, `snd_seq_delete_all_ports`), and posts the new
//! owner's `CLIENT_START` before it can create a port or set a name (`snd_seq_open`). Only the
//! old owner's `CLIENT_EXIT` can come late. So the watch reads the queue again after each
//! listing and lists again while it finds events ([`settle`]): a quiet read proves every
//! `CLIENT_START` queued before the listing has been read. A `CLIENT_START` read for a handle
//! the watch has already reported is then a new occupant of that number, and the handle is
//! reported gone and present even when the new port is identical.
//!
//! A `PORT_START` is not so: the kernel makes a port visible (`snd_seq_insert_port`) before it
//! posts the start, so a listing, quiet or not, can list a port whose own start is yet to come.
//! The first `PORT_START` read for a port the watch listed that way is the port's own. One read
//! for a port whose start was seen is a port made again on a live client: a new occupant too.
//!
//! A client exit says nothing about the occupant the listing shows, and a rename is an identity
//! change the listing shows by itself. Both matter once, for a handle a look that did not quiet
//! lists under another identity: a rename of its occupant (whose start was read) or a new
//! occupant (whose start is yet to come). The first announcement read for it tells
//! ([`Tracker::told`]): a change is the rename and costs no start read; a port exit or a start
//! is the new occupant. The classification cannot tell a change read for an earlier rename from
//! the rename of the listed identity, so a replug that follows a rename read in the same look can
//! be reported twice, never missed.
//!
//! A listing cut short is not a look; the watch asks to be woken again until one is whole, so a
//! removal it has read does not wait for an unrelated announcement.
//!
//! Listing runs on the watch's own client, never a new one: a new client announces its own start,
//! port and exit to this very port, and the watch would wake itself for ever.

use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::OwnedFd;
use std::time::Duration;

use rustix::io::dup;
use tutti_alsa::{Client, ClientId, Event, Notification, PortCaps, PortType, UmpVersion};

use super::os_error;
use super::poll::ErrorRun;
use super::ports::{address_of, handle_of};
use crate::{Error, OsPortIdentity, Port, PortHandle};

/// Looks a settle takes before it reports the last one.
const MAX_SETTLE: usize = 8;

/// Announcements kept while no look succeeds. Past it they are dropped as an overrun drops them,
/// and the next look is the truth.
const MAX_PENDING: usize = 4096;

/// Announcements one read of the port takes before it lets the settle look.
const MAX_DRAIN_EVENTS: usize = 4096;

/// What one read of the announce queue found.
#[derive(Debug, Default)]
pub(super) struct Drained {
    /// The announcements, in the order the kernel posted them.
    events: Vec<Notification>,
    /// Whether the queue held any event at all, or a read failed: a failed read is not a quiet
    /// one (an overrun, `-ENOSPC`, has lost announcements).
    any: bool,
}

impl Drained {
    /// Whether the read has taken [`MAX_DRAIN_EVENTS`]; it stops there, and the settle reads
    /// again.
    fn full(&self) -> bool {
        self.events.len() >= MAX_DRAIN_EVENTS
    }

    /// Records a failed read other than `-EAGAIN`.
    fn failed(&mut self) {
        self.any = true;
    }
}

/// What a settle found.
#[derive(Debug)]
struct Settled<T> {
    /// The last look, if one succeeded.
    seen: Option<T>,
    /// Every announcement read on the way.
    events: Vec<Notification>,
    /// Whether the last look was followed by a read that found nothing.
    quiet: bool,
}

/// Looks at the sequencer until a look is followed by a read that finds nothing, and returns that
/// look with every announcement read on the way.
///
/// A read that follows a look and finds nothing proves no event was queued before the look, so the
/// look and the announcements read before it agree. A read that finds events looks again, up to
/// [`MAX_SETTLE`] times: a sequencer that never quiets reports the last look, not quiet. A look
/// that fails (`None`: the listing was cut short) is not a look, and is retried the same way.
fn settle<T>(
    first: Drained,
    mut drain: impl FnMut() -> Drained,
    look: impl Fn() -> Option<T>,
) -> Settled<T> {
    let mut events = first.events;
    let mut seen = look();
    let mut quiet = false;
    for _ in 0..MAX_SETTLE {
        if seen.is_some() {
            let more = drain();
            if !more.any {
                quiet = true;
                break;
            }
            events.extend(more.events);
        }
        seen = look();
    }
    Settled {
        seen,
        events,
        quiet,
    }
}

/// How long to wait before looking again after `failures` wakes without a look: 10 ms, doubling,
/// up to one second.
fn backoff(failures: u32) -> Duration {
    let ms = 10_u64.saturating_mul(2_u64.pow(failures.saturating_sub(1).min(7)));
    Duration::from_millis(ms.min(1000))
}

/// What a look found, for the table to report: the whole list, and the handles that have a new
/// occupant though the list shows an identical port.
#[derive(Debug)]
pub(super) struct Report {
    pub(super) present: Vec<Port>,
    pub(super) replaced: BTreeSet<PortHandle>,
}

/// What the watch keeps between wakes: what it needs to tell a new occupant of a number from the
/// one already reported.
#[derive(Debug, Default)]
pub(super) struct Tracker {
    /// The identity each reported handle was reported under.
    known: BTreeMap<PortHandle, OsPortIdentity>,
    /// The handles of the last look reported.
    last: BTreeSet<PortHandle>,
    /// Handles first listed by a look whose settle did not quiet, so their client's start may not
    /// have been read yet: the first start read for one confirms it and is no new occupant. A
    /// handle listed by a quiet look is not here, because the quiet read proves its client's
    /// start has been read.
    unconfirmed: BTreeSet<PortHandle>,
    /// Reported handles a non-quiet look lists under another identity, and in `unconfirmed` for
    /// it: a rename of the occupant (whose start was read) or a new occupant (whose start is yet
    /// to come). The first announcement read for the handle tells: a change is the rename, a port
    /// exit or a client start the new occupant.
    undecided: BTreeSet<PortHandle>,
    /// Handles whose own `PORT_START` may not have been read: the first one read for such a
    /// handle is its own, not a port made again. The kernel makes a port visible
    /// (`snd_seq_insert_port`) before it posts the start, so even a quiet look can list a port
    /// whose start is yet to come.
    port_pending: BTreeSet<PortHandle>,
    /// Announcements read while no look succeeded; they precede the next look.
    pending: Vec<Notification>,
    /// Wakes in a row that had no look. The watch asks to be woken again until one has.
    failures: u32,
}

/// The handles of `kept` and of `listed` that `handles` still lists.
fn carried(
    kept: BTreeSet<PortHandle>,
    listed: impl Iterator<Item = PortHandle>,
    handles: &BTreeSet<PortHandle>,
) -> BTreeSet<PortHandle> {
    kept.into_iter()
        .chain(listed)
        .filter(|handle| handles.contains(handle))
        .collect()
}

/// Whether `notification` is about the client `client`.
fn on_client(handle: PortHandle, client: ClientId) -> bool {
    address_of(handle).is_some_and(|at| at.client() == client)
}

impl Tracker {
    /// When to wake without an announcement: while the last wake had no look, a removal it has
    /// read would otherwise wait for an unrelated announcement.
    pub(super) fn retry_after(&self) -> Option<Duration> {
        (self.failures > 0).then(|| backoff(self.failures))
    }

    /// Keeps `events` for the next look, within [`MAX_PENDING`].
    fn keep(&mut self, mut events: Vec<Notification>) {
        self.failures = self.failures.saturating_add(1);
        if events.len() > MAX_PENDING {
            events.clear();
        }
        self.pending = events;
    }

    /// The identities of `present` that differ from those reported.
    fn changed_in(&self, present: &[Port]) -> BTreeSet<PortHandle> {
        present
            .iter()
            .filter(|port| {
                self.known
                    .get(&port.handle)
                    .is_some_and(|known| *known != port.identity)
            })
            .map(|port| port.handle)
            .collect()
    }

    /// Takes the ports of a look as the ports there already were. The announcements read until a
    /// quiet read are those of the ports it lists (their starts), so none is held for later. If
    /// no look succeeds, the first wake that has one reports the ports.
    pub(super) fn seed(
        &mut self,
        drain: impl FnMut() -> Drained,
        look: impl Fn() -> Option<Vec<Port>>,
    ) -> Option<Report> {
        let settled = settle(Drained::default(), drain, look);
        let Some(present) = settled.seen else {
            self.keep(settled.events);
            return None;
        };
        let handles = present.iter().map(|port| port.handle).collect();
        self.unconfirmed = Self::unconfirmed_after(
            BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
            &handles,
            &settled.events,
            settled.quiet,
        );
        // A seeded port's start was read above, or came before the watch did and never will. The
        // one still to come, for a port made in the instant between, would flap a port nobody has
        // opened yet.
        self.port_pending = BTreeSet::new();
        self.last = handles;
        self.known = present
            .iter()
            .map(|port| (port.handle, port.identity.clone()))
            .collect();
        Some(Report {
            present,
            replaced: BTreeSet::new(),
        })
    }

    /// One wake: settles, then reports the look with the handles `first` and the later reads say
    /// have a new occupant. `None` if no look succeeded.
    pub(super) fn step(
        &mut self,
        first: Drained,
        drain: impl FnMut() -> Drained,
        look: impl Fn() -> Option<Vec<Port>>,
    ) -> Option<Report> {
        let Settled {
            seen,
            mut events,
            quiet,
        } = settle(first, drain, look);
        events.splice(0..0, self.pending.drain(..));
        let Some(present) = seen else {
            self.keep(events);
            return None;
        };
        self.failures = 0;
        let fold = self.replaced(&events);
        let handles = present.iter().map(|port| port.handle).collect();
        let changed = self.changed_in(&present);
        self.unconfirmed = Self::unconfirmed_after(
            fold.unconfirmed,
            &self.last,
            &changed,
            &handles,
            &events,
            quiet,
        );
        self.port_pending =
            Self::port_pending_after(fold.port_pending, &self.last, &handles, &events);
        self.undecided =
            Self::undecided_after(fold.undecided, &self.last, &changed, &handles, &events);
        self.last = handles;
        self.known = present
            .iter()
            .map(|port| (port.handle, port.identity.clone()))
            .collect();
        Some(Report {
            present,
            replaced: fold.replaced,
        })
    }

    /// The handles whose client's start may still be unread after a look: none after a quiet one;
    /// after one that did not quiet, those listed first by it or listed under another identity
    /// that no start read in `events` names and whose first announcement in `events` is not a
    /// change (a change is a rename of the occupant whose start was read; a rename not yet read
    /// is [`Tracker::undecided`] until its first announcement), and those that were unconfirmed
    /// before and still are.
    fn unconfirmed_after(
        kept: BTreeSet<PortHandle>,
        last: &BTreeSet<PortHandle>,
        changed: &BTreeSet<PortHandle>,
        handles: &BTreeSet<PortHandle>,
        events: &[Notification],
        quiet: bool,
    ) -> BTreeSet<PortHandle> {
        if quiet {
            return BTreeSet::new();
        }
        let started = |handle: PortHandle| {
            address_of(handle).is_some_and(|at| {
                events.iter().any(|&event| {
                    event == Notification::ClientStart(at.client())
                        || event == Notification::PortStart(at)
                })
            })
        };
        let listed_first = handles
            .iter()
            .filter(|&&handle| {
                (!last.contains(&handle) || changed.contains(&handle))
                    && !started(handle)
                    && Self::told(handle, events) != Some(Told::Renamed)
            })
            .copied();
        carried(kept, listed_first, handles)
    }

    /// What the first announcement in `events` about `handle`'s occupant says, if it says: a
    /// change is a rename of the occupant, and the exit of its port or the start of its client a
    /// replacement (the exit is posted before the number is free).
    fn told(handle: PortHandle, events: &[Notification]) -> Option<Told> {
        let at = address_of(handle)?;
        events.iter().find_map(|&event| match event {
            Notification::ClientChange(client) if client == at.client() => Some(Told::Renamed),
            Notification::PortChange(address) if address == at => Some(Told::Renamed),
            Notification::PortExit(address) if address == at => Some(Told::Replaced),
            Notification::ClientStart(client) if client == at.client() => Some(Told::Replaced),
            _ => None,
        })
    }

    /// The handles in [`Tracker::undecided`] after a look: those that were and still are, and the
    /// reported handles it lists under another identity whose `events` do not tell yet.
    fn undecided_after(
        kept: BTreeSet<PortHandle>,
        last: &BTreeSet<PortHandle>,
        changed: &BTreeSet<PortHandle>,
        handles: &BTreeSet<PortHandle>,
        events: &[Notification],
    ) -> BTreeSet<PortHandle> {
        let listed = handles
            .iter()
            .filter(|&&handle| {
                last.contains(&handle)
                    && changed.contains(&handle)
                    && Self::told(handle, events).is_none()
            })
            .copied();
        carried(kept, listed, handles)
    }

    /// The handles whose own `PORT_START` may be unread after a look: those that were and still
    /// are, and those listed first by it that no `PORT_START` read in `events` names.
    fn port_pending_after(
        kept: BTreeSet<PortHandle>,
        last: &BTreeSet<PortHandle>,
        handles: &BTreeSet<PortHandle>,
        events: &[Notification],
    ) -> BTreeSet<PortHandle> {
        let started = |handle: PortHandle| {
            address_of(handle).is_some_and(|at| events.contains(&Notification::PortStart(at)))
        };
        let listed_first = handles
            .iter()
            .filter(|&&handle| !last.contains(&handle) && !started(handle))
            .copied();
        carried(kept, listed_first, handles)
    }

    /// What the starts in `events` say about the reported handles.
    ///
    /// A `CLIENT_START(N)` names a new owner of the number, so every reported handle on it has a
    /// new occupant (unless it was unconfirmed, whose first start is its own), and the new
    /// owner's own `PORT_START`s are yet to come. A `PORT_START` for a reported handle is that
    /// owner's own when the handle is pending one, and otherwise a port made again on a client
    /// that lives: a new occupant too.
    fn replaced(&self, events: &[Notification]) -> Fold {
        let mut fold = Fold {
            replaced: BTreeSet::new(),
            unconfirmed: self.unconfirmed.clone(),
            undecided: self.undecided.clone(),
            port_pending: self.port_pending.clone(),
        };
        for &event in events {
            match event {
                Notification::ClientStart(client) => {
                    for &handle in self.last.iter().filter(|&&h| on_client(h, client)) {
                        fold.undecided.remove(&handle);
                        if !fold.unconfirmed.remove(&handle) {
                            fold.replaced.insert(handle);
                        }
                        fold.port_pending.insert(handle);
                    }
                }
                Notification::PortStart(at) => {
                    let handle = handle_of(at);
                    if self.last.contains(&handle) {
                        fold.unconfirmed.remove(&handle);
                        if !fold.port_pending.remove(&handle) {
                            fold.replaced.insert(handle);
                        }
                    }
                }
                Notification::PortChange(at) => {
                    let handle = handle_of(at);
                    if fold.undecided.remove(&handle) {
                        fold.unconfirmed.remove(&handle);
                    }
                }
                Notification::ClientChange(client) => {
                    for &handle in self.last.iter().filter(|&&h| on_client(h, client)) {
                        if fold.undecided.remove(&handle) {
                            fold.unconfirmed.remove(&handle);
                        }
                    }
                }
                Notification::PortExit(at) => {
                    fold.undecided.remove(&handle_of(at));
                }
                // A client's exit says nothing about the occupant a look shows; a subscription
                // and a change of the Endpoint's record are no start, exit or rename.
                _ => {}
            }
        }
        fold
    }
}

/// What [`Tracker::replaced`] found.
struct Fold {
    /// Reported handles with a new occupant.
    replaced: BTreeSet<PortHandle>,
    unconfirmed: BTreeSet<PortHandle>,
    /// [`Tracker::undecided`] after the starts, changes and exits read.
    undecided: BTreeSet<PortHandle>,
    port_pending: BTreeSet<PortHandle>,
}

/// What an announcement says about the occupant of a handle that a look lists under another
/// identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    /// The occupant was renamed.
    Renamed,
    /// A new occupant took the number.
    Replaced,
}

/// The watch client and its descriptors: what the thread reads announcements from and lists on.
#[derive(Debug)]
pub(super) struct Watch {
    pub(super) client: Client,
    /// The client's input descriptors, duplicated: the thread polls these without holding the
    /// client, and they refer to the same sequencer.
    pub(super) descriptors: Vec<OwnedFd>,
    pub(super) tracker: Tracker,
}

impl Watch {
    /// Opens the watch client named `name` and subscribes it to the announce port, so a change
    /// that happens while the first listing is taken is announced too.
    ///
    /// # Errors
    ///
    /// The call of alsa-lib or of the operating system that failed.
    pub(super) fn open(name: &str) -> Result<Self, Error> {
        let client = Client::open(name, UmpVersion::Midi2).map_err(os_error)?;
        // Write-only and not subscribable: nobody lists this port as a port.
        let port = client
            .open_port(name, PortCaps::WRITE, PortType::APPLICATION)
            .map_err(os_error)?;
        client
            .connect_from(port, tutti_alsa::Address::ANNOUNCE)
            .map_err(os_error)?;
        let descriptors = descriptors_of(&client)?;
        Ok(Self {
            client,
            descriptors,
            tracker: Tracker::default(),
        })
    }

    /// Reads every queued event; the client is non-blocking.
    pub(super) fn drain(client: &Client) -> Drained {
        let mut found = Drained::default();
        let mut errors = ErrorRun::default();
        loop {
            match client.read_event() {
                Ok(None) => return found,
                Ok(Some(event)) => {
                    errors.read();
                    found.any = true;
                    if let Event::Notification { notification, .. } = event {
                        found.events.push(notification);
                    }
                    if found.full() {
                        return found;
                    }
                }
                Err(_) => {
                    // An overrun drops announcements and is not a quiet read: it makes the
                    // settle look again. A descriptor that keeps failing ends the drain.
                    found.failed();
                    if errors.failed() {
                        return found;
                    }
                }
            }
        }
    }
}

/// The input descriptors of `client`, duplicated so they can be polled without the client.
///
/// # Errors
///
/// The code of the query or of the duplication that failed.
pub(super) fn descriptors_of(client: &Client) -> Result<Vec<OwnedFd>, Error> {
    client
        .input_descriptors()
        .map_err(os_error)?
        .into_iter()
        .map(|descriptor| {
            dup(descriptor).map_err(|errno| {
                Error::os(
                    "dup",
                    Some(errno.raw_os_error()),
                    std::io::Error::from_raw_os_error(errno.raw_os_error()),
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
