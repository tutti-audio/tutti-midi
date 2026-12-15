//! The thread's loop: lists the ports, then waits on the wake socket, the watch and every input,
//! and reads what is ready, until the client is closed.
//!
//! A wake takes no memory of its own: the descriptors are waited on through one epoll object and
//! one buffer, both made when the thread starts, so delivering what an input receives allocates
//! nothing. Listing the ports does.
//!
//! Every wake is bounded: the watch's read takes at most 4096 events, and each input's at most
//! [`MAX_READ_EVENTS`]. What is left in alsa-lib's own buffer is read at the next turn, which
//! waits for nothing.

use std::os::unix::net::UnixStream;
use std::time::Duration;

use super::client::ThreadState;
use super::input::{MAX_READ_EVENTS, ThreadInput};
use super::poll::{FIRST_INPUT, Poller, Readiness, WAKE, WATCH, drain_wake};
use super::ports::look;
use super::watch::Watch;
use crate::Error;
use crate::core::Core;

/// The thread's body.
///
/// # Errors
///
/// What ends the client: a failed wait or a failed descriptor of the watch.
pub(super) fn run(core: &Core, state: ThreadState) -> Result<(), Error> {
    let (watch, wake, own) = state.into_thread();
    let result = serve(core, watch, &wake);
    // The watch client is closed when `serve` returns: only then is it not this crate's.
    drop(own);
    result
}

/// What [`run`] does with the watch and the wake socket.
fn serve(core: &Core, mut watch: Watch, wake: &UnixStream) -> Result<(), Error> {
    let os = |call, error: std::io::Error| Error::os(call, error.raw_os_error(), error);
    let mut poller = Poller::new().map_err(|error| os("epoll_create", error))?;
    poller
        .add(wake, WAKE)
        .map_err(|error| os("epoll_ctl", error))?;
    for descriptor in &watch.descriptors {
        poller
            .add(descriptor, WATCH)
            .map_err(|error| os("epoll_ctl", error))?;
    }
    let mut inputs: Vec<ThreadInput> = Vec::new();
    let mut next_token = FIRST_INPUT;

    // The first listing: the announcements read until a quiet look are those of the ports it
    // lists. Until a look succeeds, the retry timer asks for another.
    let first = {
        let Watch {
            client, reports, ..
        } = &mut watch;
        reports.first_report(
            || Watch::read_announcements(client),
            || look(client, |id| core.platform.is_own(id)),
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
        for mut input in core.platform.take_pending() {
            input.token = next_token;
            next_token += 1;
            let added = input
                .descriptors
                .iter()
                .try_for_each(|descriptor| poller.add(descriptor, input.token));
            match added {
                Ok(()) => inputs.push(input),
                Err(error) => {
                    input.state.status.fail(os("epoll_ctl", error));
                    core.notify();
                }
            }
        }
        let mut at = 0;
        while at < inputs.len() {
            if inputs[at].state.status.is_closed() {
                let input = inputs.swap_remove(at);
                for descriptor in &input.descriptors {
                    poller.remove(descriptor);
                }
            } else {
                at += 1;
            }
        }

        let buffered = inputs.iter().any(|input| input.buffered);
        let retry = watch.reports.retry_after();
        let timeout = if buffered {
            Some(Duration::ZERO)
        } else {
            retry
        };
        let mut woken = false;
        let mut found = false;
        let mut watched = Readiness::Idle;
        for (token, readiness) in poller
            .wait(timeout)
            .map_err(|error| os("epoll_wait", error))?
        {
            found = true;
            match token {
                WAKE => woken = true,
                WATCH => watched = watched.worse(readiness),
                token => {
                    if let Some(input) = inputs.iter_mut().find(|input| input.token == token) {
                        input.readiness = input.readiness.worse(readiness);
                    }
                }
            }
        }
        if woken {
            drain_wake(wake);
        }
        // Stop is checked first.
        if core.is_closed() {
            return Ok(());
        }

        let mut delivered = false;
        match watched {
            Readiness::Broken => {
                return Err(Error::os(
                    "epoll_wait",
                    None,
                    std::io::Error::other("the descriptor of the sequencer's announce port failed"),
                ));
            }
            Readiness::Ready => delivered |= look_again(core, &mut watch, true),
            Readiness::Idle if !found && !buffered && retry.is_some() => {
                delivered |= look_again(core, &mut watch, false);
            }
            Readiness::Idle => {}
        }
        for input in &mut inputs {
            let readiness = std::mem::replace(&mut input.readiness, Readiness::Idle);
            if readiness != Readiness::Idle || input.buffered {
                delivered |= input.read(core, MAX_READ_EVENTS);
            }
        }
        if delivered {
            core.notify();
        }
    }
}

/// One look at the ports and what it reports, after a wake that read the announce port
/// (`announced`) or a retry timer. Returns whether an event was queued.
fn look_again(core: &Core, watch: &mut Watch, announced: bool) -> bool {
    let Watch {
        client, reports, ..
    } = watch;
    let first = if announced {
        Watch::read_announcements(client)
    } else {
        Default::default()
    };
    let report = reports.next_report(
        first,
        || Watch::read_announcements(client),
        || look(client, |id| core.platform.is_own(id)),
    );
    report
        .is_some_and(|report| core.list(report.present, |handle| report.replaced.contains(&handle)))
}
