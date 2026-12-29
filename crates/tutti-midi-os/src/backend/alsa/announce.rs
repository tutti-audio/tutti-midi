//! Listening to the sequencer's announcements of ports that come and go.
//!
//! The kernel's `System:Announce` port sends an event whenever a client or port starts, exits or
//! changes. The thread's announce client is subscribed to it. On an event the thread lists the
//! ports again and reports the difference; a burst of events is one listing.
//!
//! What the events add is which id the kernel gave to a *new* client. The kernel frees a
//! client number and posts every `PORT_EXIT` of the old owner under one lock before the number
//! can be taken again (`seq_free_client1`, `snd_seq_delete_all_ports`), and posts the new
//! owner's `CLIENT_START` before it can create a port or set a name (`snd_seq_open`). Only the
//! old owner's `CLIENT_EXIT` can come late. So the announce client reads the queue again after each
//! listing and lists again while it finds events ([`list_until_quiet`]): a quiet read proves every
//! `CLIENT_START` queued before the listing has been read. A `CLIENT_START` read for an id
//! the announce client has already reported is then a new owner of that number, and the id is
//! reported gone and present even when the new port is identical.
//!
//! A `PORT_START` is not so: the kernel makes a port visible (`snd_seq_insert_port`) before it
//! posts the start, so a listing, quiet or not, can list a port whose own start is yet to come. The
//! first `PORT_START` read for a port the announce client listed that way is the port's own. One
//! read for a port whose start was seen is a port made again on a live client: a new owner too.
//!
//! A client exit says nothing about the owner the listing shows, and a rename is an identity change
//! the listing shows by itself. Both matter once, for an id a look that did not quiet lists under
//! another identity: a rename of its owner (whose start was read) or a new owner (whose start is
//! yet to come). The first announcement read for it tells ([`PortReports::change_of`]): a change is
//! the rename and costs no start read; a port exit or a start is the new owner. The classification
//! cannot tell a change read for an earlier rename from the rename of the listed identity, so a
//! replug that follows a rename read in the same look can be reported twice, never missed.
//!
//! A listing cut short is not a look; the announce client asks to be woken again until one is
//! whole, so a removal it has read does not wait for an unrelated announcement.
//!
//! Listing runs on the announce client itself, never on a new client: a new client announces its
//! own start, port and exit to this very port, and the announce client would wake itself for ever.

use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::OwnedFd;
use std::time::Duration;

use rustix::io::fcntl_dupfd_cloexec;
use tutti_alsa::{Client, ClientId, Event, MidiVersion, Notification, PortCaps, PortType};

use super::error::os_error;
use super::listing::{port_address, port_id};
use super::read_failures::ReadFailures;
use crate::custom::Listing;
use crate::{Error, OsPortIdentity, Port, PortId};

/// Looks `list_until_quiet` takes after the first before it reports the last one.
const MAX_RELOOKS: usize = 8;

/// Announcements kept while no look succeeds. Past it they are dropped as an overrun drops them,
/// and the next look is the truth.
const MAX_PENDING: usize = 4096;

/// Announcements one read of the port takes before it lets the list_until_quiet look.
const MAX_ANNOUNCEMENTS_READ: usize = 4096;

/// What one read of the announce queue found.
#[derive(Debug, Default)]
pub(super) struct Announcements {
    /// The announcements, in the order the kernel posted them.
    events: Vec<Notification>,
    /// Whether the queue had any event at all, or a read failed: a failed read is not a quiet
    /// one (an overrun, `-ENOSPC`, has lost announcements).
    any: bool,
}

impl Announcements {
    /// Whether the read has taken [`MAX_ANNOUNCEMENTS_READ`]; it stops there, and the
    /// list_until_quiet reads again.
    fn is_full(&self) -> bool {
        self.events.len() >= MAX_ANNOUNCEMENTS_READ
    }

    /// Records a failed read other than `-EAGAIN`.
    fn record_failure(&mut self) {
        self.any = true;
    }
}

/// What a list_until_quiet found.
#[derive(Debug)]
struct Listed<T> {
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
/// [`MAX_RELOOKS`] times: a sequencer that never quiets reports the last look, not quiet. A look
/// that fails (`None`: the listing was cut short) is not a look, and is retried the same way.
fn list_until_quiet<T>(
    first: Announcements,
    mut read_announcements: impl FnMut() -> Announcements,
    list_ports: impl Fn() -> Option<T>,
) -> Listed<T> {
    let mut events = first.events;
    let mut seen = list_ports();
    let mut quiet = false;
    for _ in 0..MAX_RELOOKS {
        if seen.is_some() {
            let more = read_announcements();
            if !more.any {
                quiet = true;
                break;
            }
            events.extend(more.events);
        }
        seen = list_ports();
    }
    Listed {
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

/// What the announce client keeps between wakes: what it needs to tell a new owner of a number from
/// the one already reported.
#[derive(Debug, Default)]
pub(super) struct PortReports {
    /// The identity each reported id was reported under.
    known: BTreeMap<PortId, OsPortIdentity>,
    /// The ids of the last look reported.
    last: BTreeSet<PortId>,
    /// Ids first listed by a look whose list_until_quiet did not quiet, so their client's start may
    /// not have been read yet: the first start read for one confirms it and is no new owner. A id
    /// listed by a quiet look is not here, because the quiet read proves its client's start has
    /// been read.
    start_unread: BTreeSet<PortId>,
    /// PortReports ids a non-quiet look lists under another identity, and in `start_unread` for
    /// it: a rename of the owner (whose start was read) or a new owner (whose start is yet
    /// to come). The first announcement read for the id tells: a change is the rename, a port
    /// exit or a client start the new owner.
    renamed_or_replaced: BTreeSet<PortId>,
    /// Ids whose own `PORT_START` may not have been read: the first one read for such a
    /// id is its own, not a port made again. The kernel makes a port visible
    /// (`snd_seq_insert_port`) before it posts the start, so even a quiet look can list a port
    /// whose start is yet to come.
    port_start_unread: BTreeSet<PortId>,
    /// Announcements read while no look succeeded; they precede the next look.
    pending: Vec<Notification>,
    /// Wakes in a row that had no look. The announce client asks to be woken again until one has.
    failures: u32,
    /// Whether the last look was not followed by a quiet read: announcements may still be in
    /// alsa-lib's buffer, which no descriptor shows, so the announce client reads again without
    /// waiting.
    unquiet: bool,
}

/// The ids of `kept` and of `listed` that `ids` still lists.
fn carry_over(
    kept: BTreeSet<PortId>,
    listed: impl Iterator<Item = PortId>,
    ids: &BTreeSet<PortId>,
) -> BTreeSet<PortId> {
    kept.into_iter()
        .chain(listed)
        .filter(|id| ids.contains(id))
        .collect()
}

/// Whether `notification` is about the client `client`.
fn is_on_client(id: PortId, client: ClientId) -> bool {
    port_address(id).is_some_and(|at| at.client() == client)
}

impl PortReports {
    /// When to wake without an announcement: while the last wake had no look, a removal it has
    /// read would otherwise wait for an unrelated announcement; and at once, while the last read
    /// did not come to a quiet one.
    pub(super) fn retry_after(&self) -> Option<Duration> {
        if self.failures > 0 {
            Some(backoff(self.failures))
        } else {
            self.unquiet.then_some(Duration::ZERO)
        }
    }

    /// Keeps `events` for the next look, within [`MAX_PENDING`].
    fn defer(&mut self, mut events: Vec<Notification>) {
        self.failures = self.failures.saturating_add(1);
        if events.len() > MAX_PENDING {
            events.clear();
        }
        self.pending = events;
    }

    /// The identities of `present` that differ from those reported.
    fn changed_in(&self, present: &[Port]) -> BTreeSet<PortId> {
        present
            .iter()
            .filter(|port| {
                self.known
                    .get(&port.id)
                    .is_some_and(|known| *known != port.identity)
            })
            .map(|port| port.id)
            .collect()
    }

    /// Takes the ports of a look as the ports there already were. The announcements read until a
    /// quiet read are those of the ports it lists (their starts), so none is kept for later. If
    /// no look succeeds, the first wake that has one reports the ports.
    pub(super) fn first_report(
        &mut self,
        read_announcements: impl FnMut() -> Announcements,
        list_ports: impl Fn() -> Option<Vec<Port>>,
    ) -> Option<Listing> {
        let listed = list_until_quiet(Announcements::default(), read_announcements, list_ports);
        let Some(present) = listed.seen else {
            self.defer(listed.events);
            return None;
        };
        self.unquiet = !listed.quiet;
        let ids = present.iter().map(|port| port.id).collect();
        self.start_unread = Self::start_unread_after(
            BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
            &ids,
            &listed.events,
            listed.quiet,
        );
        // A seeded port's start was read above, or came before the announce client did and never will. The
        // one still to come, for a port made in the instant between, would flap a port nobody has
        // opened yet.
        self.port_start_unread = BTreeSet::new();
        self.last = ids;
        self.known = present
            .iter()
            .map(|port| (port.id, port.identity.clone()))
            .collect();
        Some(Listing {
            ports: present,
            replaced: BTreeSet::new(),
        })
    }

    /// One wake: looks until quiet, then reports the look with the ids `first` and the later reads
    /// say have a new owner. `None` if no look succeeded.
    pub(super) fn next_report(
        &mut self,
        first: Announcements,
        read_announcements: impl FnMut() -> Announcements,
        list_ports: impl Fn() -> Option<Vec<Port>>,
    ) -> Option<Listing> {
        let Listed {
            seen,
            mut events,
            quiet,
        } = list_until_quiet(first, read_announcements, list_ports);
        events.splice(0..0, self.pending.drain(..));
        let Some(present) = seen else {
            self.defer(events);
            return None;
        };
        self.failures = 0;
        self.unquiet = !quiet;
        let fold = self.read_starts(&events);
        let ids = present.iter().map(|port| port.id).collect();
        let changed = self.changed_in(&present);
        self.start_unread = Self::start_unread_after(
            fold.start_unread,
            &self.last,
            &changed,
            &ids,
            &events,
            quiet,
        );
        self.port_start_unread =
            Self::port_start_unread_after(fold.port_start_unread, &self.last, &ids, &events);
        self.renamed_or_replaced = Self::renamed_or_replaced_after(
            fold.renamed_or_replaced,
            &self.last,
            &changed,
            &ids,
            &events,
        );
        self.last = ids;
        self.known = present
            .iter()
            .map(|port| (port.id, port.identity.clone()))
            .collect();
        Some(Listing {
            ports: present,
            replaced: fold.replaced,
        })
    }

    /// The ids whose client's start may still be unread after a look: none after a quiet one; after
    /// one that did not quiet, those listed first by it or listed under another identity that no
    /// start read in `events` names and whose first announcement in `events` is not a change (a
    /// change is a rename of the owner whose start was read; a rename not yet read is
    /// [`PortReports::renamed_or_replaced`] until its first announcement), and those that were
    /// start_unread before and still are.
    fn start_unread_after(
        kept: BTreeSet<PortId>,
        last: &BTreeSet<PortId>,
        changed: &BTreeSet<PortId>,
        ids: &BTreeSet<PortId>,
        events: &[Notification],
        quiet: bool,
    ) -> BTreeSet<PortId> {
        if quiet {
            return BTreeSet::new();
        }
        let started = |id: PortId| {
            port_address(id).is_some_and(|at| {
                events.iter().any(|&event| {
                    event == Notification::ClientStart(at.client())
                        || event == Notification::PortStart(at)
                })
            })
        };
        let listed_first = ids
            .iter()
            .filter(|&&id| {
                (!last.contains(&id) || changed.contains(&id))
                    && !started(id)
                    && Self::change_of(id, events) != Some(Change::Renamed)
            })
            .copied();
        carry_over(kept, listed_first, ids)
    }

    /// What the first announcement in `events` about `id`'s owner says, if it says: a
    /// change is a rename of the owner, and the exit of its port or the start of its client a
    /// replacement (the exit is posted before the number is free).
    fn change_of(id: PortId, events: &[Notification]) -> Option<Change> {
        let at = port_address(id)?;
        events.iter().find_map(|&event| match event {
            Notification::ClientChange(client) if client == at.client() => Some(Change::Renamed),
            Notification::PortChange(address) if address == at => Some(Change::Renamed),
            Notification::PortExit(address) if address == at => Some(Change::Replaced),
            Notification::ClientStart(client) if client == at.client() => Some(Change::Replaced),
            _ => None,
        })
    }

    /// The ids in [`PortReports::renamed_or_replaced`] after a look: those that were and still are,
    /// and the reported ids it lists under another identity whose `events` do not tell yet.
    fn renamed_or_replaced_after(
        kept: BTreeSet<PortId>,
        last: &BTreeSet<PortId>,
        changed: &BTreeSet<PortId>,
        ids: &BTreeSet<PortId>,
        events: &[Notification],
    ) -> BTreeSet<PortId> {
        let listed = ids
            .iter()
            .filter(|&&id| {
                last.contains(&id) && changed.contains(&id) && Self::change_of(id, events).is_none()
            })
            .copied();
        carry_over(kept, listed, ids)
    }

    /// The ids whose own `PORT_START` may be unread after a look: those that were and still
    /// are, and those listed first by it that no `PORT_START` read in `events` names.
    fn port_start_unread_after(
        kept: BTreeSet<PortId>,
        last: &BTreeSet<PortId>,
        ids: &BTreeSet<PortId>,
        events: &[Notification],
    ) -> BTreeSet<PortId> {
        let started = |id: PortId| {
            port_address(id).is_some_and(|at| events.contains(&Notification::PortStart(at)))
        };
        let listed_first = ids
            .iter()
            .filter(|&&id| !last.contains(&id) && !started(id))
            .copied();
        carry_over(kept, listed_first, ids)
    }

    /// What the starts in `events` say about the reported ids.
    ///
    /// A `CLIENT_START(N)` names a new owner of the number, so every reported id on it has a
    /// new owner (unless it was start_unread, whose first start is its own), and the new
    /// owner's own `PORT_START`s are yet to come. A `PORT_START` for a reported id is that
    /// owner's own when the id is pending one, and otherwise a port made again on a client
    /// that lives: a new owner too.
    fn read_starts(&self, events: &[Notification]) -> Starts {
        let mut fold = Starts {
            replaced: BTreeSet::new(),
            start_unread: self.start_unread.clone(),
            renamed_or_replaced: self.renamed_or_replaced.clone(),
            port_start_unread: self.port_start_unread.clone(),
        };
        for &event in events {
            match event {
                Notification::ClientStart(client) => {
                    for &id in self.last.iter().filter(|&&h| is_on_client(h, client)) {
                        fold.renamed_or_replaced.remove(&id);
                        if !fold.start_unread.remove(&id) {
                            fold.replaced.insert(id);
                        }
                        fold.port_start_unread.insert(id);
                    }
                }
                Notification::PortStart(at) => {
                    let id = port_id(at);
                    if self.last.contains(&id) {
                        fold.start_unread.remove(&id);
                        if !fold.port_start_unread.remove(&id) {
                            fold.replaced.insert(id);
                        }
                    }
                }
                Notification::PortChange(at) => {
                    let id = port_id(at);
                    if fold.renamed_or_replaced.remove(&id) {
                        fold.start_unread.remove(&id);
                    }
                }
                Notification::ClientChange(client) => {
                    for &id in self.last.iter().filter(|&&h| is_on_client(h, client)) {
                        if fold.renamed_or_replaced.remove(&id) {
                            fold.start_unread.remove(&id);
                        }
                    }
                }
                Notification::PortExit(at) => {
                    fold.renamed_or_replaced.remove(&port_id(at));
                }
                // A client's exit says nothing about the owner a look shows; a subscription
                // and a change of the Endpoint's record are no start, exit or rename.
                _ => {}
            }
        }
        fold
    }
}

/// What [`PortReports::read_starts`] found.
struct Starts {
    /// PortReports ids with a new owner.
    replaced: BTreeSet<PortId>,
    start_unread: BTreeSet<PortId>,
    /// [`PortReports::renamed_or_replaced`] after the starts, changes and exits read.
    renamed_or_replaced: BTreeSet<PortId>,
    port_start_unread: BTreeSet<PortId>,
}

/// What an announcement says about the owner of an id that a look lists under another
/// identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    /// The owner was renamed.
    Renamed,
    /// A new owner took the number.
    Replaced,
}

/// The announce client and its descriptors: what the thread reads announcements from and lists on.
#[derive(Debug)]
pub(super) struct AnnounceClient {
    pub(super) client: Client,
    /// The client's input descriptors, duplicated: the thread polls these without holding the
    /// client, and they refer to the same sequencer.
    pub(super) descriptors: Vec<OwnedFd>,
    pub(super) reports: PortReports,
}

impl AnnounceClient {
    /// Opens the announce client named `name` and subscribes it to the announce port, so a change
    /// that happens while the first listing is taken is announced too.
    ///
    /// # Errors
    ///
    /// The call of alsa-lib or of the operating system that failed.
    pub(super) fn open(name: &str) -> Result<Self, Error> {
        let client = Client::open(name, MidiVersion::Midi2).map_err(os_error)?;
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
            reports: PortReports::default(),
        })
    }

    /// Reads every queued event; the client is non-blocking.
    pub(super) fn read_announcements(client: &Client) -> Announcements {
        let mut found = Announcements::default();
        let mut failures = ReadFailures::default();
        loop {
            match client.read_event() {
                Ok(None) => return found,
                Ok(Some(event)) => {
                    failures.record_success();
                    found.any = true;
                    if let Event::Notification { notification, .. } = event {
                        found.events.push(notification);
                    }
                    if found.is_full() {
                        return found;
                    }
                }
                Err(_) => {
                    // An overrun drops announcements and is not a quiet read: it makes the
                    // list_until_quiet look again. A descriptor that keeps failing ends the read.
                    found.record_failure();
                    if failures.record_failure() {
                        return found;
                    }
                }
            }
        }
    }
}

/// The input descriptors of `client`, duplicated so they can be polled without the client.
///
/// A program that this one starts is not given them, as it is not given those of alsa-lib: the
/// kernel keeps a client for as long as any process has a descriptor of it.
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
            fcntl_dupfd_cloexec(descriptor, 0)
                .map_err(|errno| Error::from_io("fcntl(F_DUPFD_CLOEXEC)", errno.into()))
        })
        .collect()
}

#[cfg(test)]
mod tests;
