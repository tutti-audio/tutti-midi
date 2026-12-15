//! Waiting on the sequencer's descriptors, and the thread's loop.
//!
//! A non-blocking client is read until it is empty, then waited on here. The sequencer's
//! descriptors are level-triggered, so an event that arrives between the last read and the wait
//! wakes it, and "read until empty, then poll" loses nothing. `POLLERR`, `POLLHUP` and
//! `POLLNVAL` on a descriptor mean the client failed; the read that follows reports it.

use std::io::{self, Read};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use web_time::Instant;

use super::client::Parts;
use super::input::Registered;
use super::watch::Watch;
use crate::Error;
use crate::client::Core;

/// Read errors in a row a reader puts up with before it stops.
pub(super) const MAX_DRAIN_ERRORS: usize = 8;

/// Read errors in a row, which end a reader at [`MAX_DRAIN_ERRORS`]. A read that succeeds starts
/// the count again, so scattered errors in a long burst do not end the reader with events unread.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ErrorRun(usize);

impl ErrorRun {
    /// Counts an error; true when the run has reached the limit.
    pub(super) fn failed(&mut self) -> bool {
        self.0 += 1;
        self.0 >= MAX_DRAIN_ERRORS
    }

    /// A read succeeded.
    pub(super) fn read(&mut self) {
        self.0 = 0;
    }
}

/// What a wait found on one descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Readiness {
    /// Nothing.
    Idle,
    /// The descriptor is readable.
    Ready,
    /// The descriptor reports an error or a hang-up: the client failed.
    Broken,
}

/// What `revents` says: broken first, then readable.
fn classify(revents: PollFlags) -> Readiness {
    if revents.intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL) {
        Readiness::Broken
    } else if revents.contains(PollFlags::IN) {
        Readiness::Ready
    } else {
        Readiness::Idle
    }
}

/// The worse of two readings of one client's descriptors: broken, then ready, then idle.
fn worse(a: Readiness, b: Readiness) -> Readiness {
    match (a, b) {
        (Readiness::Broken, _) | (_, Readiness::Broken) => Readiness::Broken,
        (Readiness::Ready, _) | (_, Readiness::Ready) => Readiness::Ready,
        _ => Readiness::Idle,
    }
}

/// What one wait found.
#[derive(Debug)]
pub(super) struct Waited {
    /// Whether the wake socket is readable.
    pub(super) woken: bool,
    /// One reading per group of descriptors, in the order given.
    pub(super) groups: Vec<Readiness>,
}

/// Waits until the wake socket or a descriptor of a group is readable or failed, or `timeout`
/// passes (no timeout waits for ever). An interrupted wait goes again with the time left.
///
/// # Errors
///
/// The operating system's error of `poll`, but an interrupted wait.
pub(super) fn wait(
    wake: &impl AsFd,
    groups: &[&[OwnedFd]],
    timeout: Option<Duration>,
) -> io::Result<Waited> {
    let deadline = timeout.and_then(|timeout| Instant::now().checked_add(timeout));
    let mut polls = Vec::with_capacity(1 + groups.iter().map(|group| group.len()).sum::<usize>());
    polls.push(PollFd::new(wake, PollFlags::IN));
    for descriptor in groups.iter().flat_map(|group| group.iter()) {
        polls.push(PollFd::new(descriptor, PollFlags::IN));
    }
    loop {
        let left =
            deadline.map(|deadline| timespec(deadline.saturating_duration_since(Instant::now())));
        match poll(&mut polls, left.as_ref()) {
            Ok(_) => break,
            Err(Errno::INTR) => {}
            Err(errno) => return Err(errno.into()),
        }
    }
    let woken = !polls[0].revents().is_empty();
    let mut revents = polls[1..].iter().map(|poll| classify(poll.revents()));
    let groups = groups
        .iter()
        .map(|group| {
            revents
                .by_ref()
                .take(group.len())
                .fold(Readiness::Idle, worse)
        })
        .collect();
    Ok(Waited { woken, groups })
}

/// `poll`'s timeout for `duration`, saturating.
fn timespec(duration: Duration) -> Timespec {
    Timespec {
        tv_sec: i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(duration.subsec_nanos()),
    }
}

/// Reads and discards what the wake socket holds; it is non-blocking.
fn drain_wake(mut wake: &UnixStream) {
    let mut sink = [0_u8; 64];
    while matches!(wake.read(&mut sink), Ok(n) if n > 0) {}
}

/// The thread's body: lists the ports, then waits on the wake socket, the watch and every input,
/// and reads what is ready, until the client is closed.
///
/// Every wake is bounded: at most [`MAX_DRAIN_EVENTS`](super::watch) events of the watch and of
/// each input.
///
/// # Errors
///
/// What ends the client: a failed wait or a failed descriptor of the watch.
pub(super) fn run(core: &Core, parts: Parts) -> Result<(), Error> {
    let (mut watch, wake, _own) = parts.into_thread();
    let mut inputs: Vec<Registered> = Vec::new();

    // The first listing: the announcements read until a quiet look are those of the ports it
    // lists. Until a look succeeds, the retry timer asks for another.
    let first = {
        let Watch {
            client, tracker, ..
        } = &mut watch;
        tracker.seed(
            || Watch::drain(client),
            || super::ports::look(client, |id| core.platform.is_own(id)),
        )
    };
    if let Some(report) = first
        && core.list(report.present, |handle| report.replaced.contains(&handle))
    {
        core.notify();
    }

    loop {
        if core.is_closed() {
            return Ok(());
        }
        inputs.extend(core.platform.take_pending());
        inputs.retain(|input| !input.state.status.is_closed());

        let timeout = watch.tracker.retry_after();
        let waited = {
            let groups: Vec<&[OwnedFd]> = std::iter::once(&watch.descriptors[..])
                .chain(inputs.iter().map(|input| &input.descriptors[..]))
                .collect();
            wait(&wake, &groups, timeout)
                .map_err(|error| Error::os("poll", error.raw_os_error(), error))?
        };
        if waited.woken {
            drain_wake(&wake);
        }
        // Stop is checked first.
        if core.is_closed() {
            return Ok(());
        }

        let mut delivered = false;
        let timed_out = !waited.woken
            && timeout.is_some()
            && waited.groups.iter().all(|group| *group == Readiness::Idle);
        match waited.groups[0] {
            Readiness::Broken => {
                return Err(Error::os(
                    "poll",
                    None,
                    io::Error::other("the descriptor of the sequencer's announce port failed"),
                ));
            }
            Readiness::Ready => delivered |= look(core, &mut watch, true),
            Readiness::Idle if timed_out => delivered |= look(core, &mut watch, false),
            Readiness::Idle => {}
        }
        for (input, readiness) in inputs.iter_mut().zip(&waited.groups[1..]) {
            if *readiness != Readiness::Idle {
                delivered |= input.read(core);
            }
        }
        if delivered {
            core.notify();
        }
    }
}

/// One look at the ports and what it reports, after a wake that read the announce port
/// (`announced`) or a retry timer. Returns whether an event was queued.
fn look(core: &Core, watch: &mut Watch, announced: bool) -> bool {
    let Watch {
        client, tracker, ..
    } = watch;
    let first = if announced {
        Watch::drain(client)
    } else {
        Default::default()
    };
    let report = tracker.step(
        first,
        || Watch::drain(client),
        || super::ports::look(client, |id| core.platform.is_own(id)),
    );
    report
        .is_some_and(|report| core.list(report.present, |handle| report.replaced.contains(&handle)))
}

#[cfg(test)]
mod tests;
