//! Waiting on the sequencer's descriptors and the wake socket.
//!
//! An epoll object holds every descriptor the thread waits on, so a wait takes no memory: the
//! descriptors are added and removed when a client opens and closes, and a wait fills a buffer
//! made once. The sequencer's descriptors are level-triggered, so an event that arrives between
//! the last read and the wait wakes it. That covers what the kernel holds. alsa-lib also holds
//! events in a buffer of its own that no descriptor shows, so a reader that stops before it has
//! read everything (at its cap per wake) asks to be read again without a wait.
//! `EPOLLERR` and `EPOLLHUP` on a descriptor mean the client failed; the read that follows
//! reports it.

use std::io::{self, Read};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use rustix::buffer::spare_capacity;
use rustix::event::Timespec;
use rustix::event::epoll::{self, EventData, EventFlags};
use rustix::io::Errno;
use web_time::Instant;

/// The token of the wake socket.
pub(super) const WAKE: u64 = 0;
/// The token of the announce client's descriptors.
pub(super) const ANNOUNCE: u64 = 1;
/// The first token of an input; each takes the next.
pub(super) const FIRST_INPUT: u64 = 2;

/// The most descriptors one wait reports. Those it does not report are reported by the next
/// wait: the descriptors are level-triggered.
const MAX_REPORTED: usize = 64;

/// What a wait found on a descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Readiness {
    /// Nothing.
    Idle,
    /// The descriptor is readable.
    Ready,
    /// The descriptor reports an error or a hang-up: the client failed.
    Broken,
}

impl Readiness {
    /// What `flags` says: broken first, then readable.
    fn of(flags: EventFlags) -> Self {
        if flags.intersects(EventFlags::ERR | EventFlags::HUP) {
            Self::Broken
        } else if flags.contains(EventFlags::IN) {
            Self::Ready
        } else {
            Self::Idle
        }
    }

    /// The worse of two readings of one client's descriptors: broken, then ready, then idle.
    pub(super) fn worse(self, other: Self) -> Self {
        match (self, other) {
            (Self::Broken, _) | (_, Self::Broken) => Self::Broken,
            (Self::Ready, _) | (_, Self::Ready) => Self::Ready,
            _ => Self::Idle,
        }
    }
}

/// The descriptors the thread waits on.
pub(super) struct Poller {
    epoll: OwnedFd,
    reported: Vec<epoll::Event>,
}

impl std::fmt::Debug for Poller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Poller").finish_non_exhaustive()
    }
}

impl Poller {
    /// An epoll object, and the buffer its waits fill.
    pub(super) fn new() -> io::Result<Self> {
        Ok(Self {
            epoll: epoll::create(epoll::CreateFlags::CLOEXEC)?,
            reported: Vec::with_capacity(MAX_REPORTED),
        })
    }

    /// Waits on `descriptor`, reporting it as `token`.
    pub(super) fn add(&self, descriptor: &impl AsFd, token: u64) -> io::Result<()> {
        epoll::add(
            &self.epoll,
            descriptor,
            EventData::new_u64(token),
            EventFlags::IN,
        )?;
        Ok(())
    }

    /// Stops waiting on `descriptor`, which is still open.
    pub(super) fn remove(&self, descriptor: &impl AsFd) {
        // A descriptor that is not there is already not waited on.
        let _ = epoll::delete(&self.epoll, descriptor);
    }

    /// Waits until a descriptor is readable or failed, or `timeout` passes (no timeout waits for
    /// ever; a zero one does not wait). Returns the descriptors found, one reading each, as the
    /// token it was added under. An interrupted wait goes again.
    pub(super) fn wait(
        &mut self,
        timeout: Option<Duration>,
    ) -> io::Result<impl Iterator<Item = (u64, Readiness)> + '_> {
        let deadline = timeout.and_then(|timeout| Instant::now().checked_add(timeout));
        loop {
            // After an interruption the wait goes on for the time that is left.
            let left = deadline
                .map(|deadline| timespec(deadline.saturating_duration_since(Instant::now())));
            self.reported.clear();
            match epoll::wait(
                &self.epoll,
                spare_capacity(&mut self.reported),
                left.as_ref(),
            ) {
                Ok(_) => break,
                Err(Errno::INTR) => {}
                Err(errno) => return Err(errno.into()),
            }
        }
        Ok(self.reported.drain(..).map(|event| {
            let flags = event.flags;
            (event.data.u64(), Readiness::of(flags))
        }))
    }
}

/// `epoll`'s timeout for `duration`, saturating.
fn timespec(duration: Duration) -> Timespec {
    Timespec {
        tv_sec: i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(duration.subsec_nanos()),
    }
}

/// Reads and discards what the wake socket holds; it is non-blocking.
pub(super) fn drain_wake(mut wake: &UnixStream) {
    let mut sink = [0_u8; 64];
    while matches!(wake.read(&mut sink), Ok(n) if n > 0) {}
}

#[cfg(test)]
mod tests;
