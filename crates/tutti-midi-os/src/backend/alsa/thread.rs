//! The thread's loop: lists the ports, then waits on the wake socket, the announce client and every input,
//! and reads what is ready, until the client is closed.
//!
//! A wake takes no memory of its own: the descriptors are waited on through one epoll object and
//! one buffer, both made when the thread starts, so delivering what an input receives allocates
//! nothing. Listing the ports does.
//!
//! Every wake is bounded: the announce client's read takes at most 4096 events, and each input's at most
//! [`MAX_READ_EVENTS`]. What is left in alsa-lib's own buffer is read at the next turn, which
//! waits for nothing.

use std::os::unix::net::UnixStream;
use std::time::Duration;

use super::announce::AnnounceClient;
use super::client::{Shared, ThreadState};
use super::input::{MAX_READ_EVENTS, ThreadInput};
use super::poll::{ANNOUNCE, FIRST_INPUT, Poller, Readiness, WAKE, drain_wake};
use super::ports::look;
use crate::Error;
use crate::custom::Context;

/// The thread's body.
///
/// # Errors
///
/// What ends the client: a failed wait or a failed descriptor of the announce client.
pub(super) fn run(context: &Context, shared: &Shared, state: ThreadState) -> Result<(), Error> {
    let (announce, wake, own) = state.into_thread();
    let result = run_loop(context, shared, announce, &wake);
    // The announce client is closed when `run_loop` returns: only then is it not this crate's.
    drop(own);
    result
}

/// What [`run`] does with the announce client and the wake socket.
fn run_loop(
    context: &Context,
    shared: &Shared,
    mut announce: AnnounceClient,
    wake: &UnixStream,
) -> Result<(), Error> {
    let os = |call, error: std::io::Error| Error::os(call, error.raw_os_error(), error);
    let mut poller = Poller::new().map_err(|error| os("epoll_create", error))?;
    poller
        .add(wake, WAKE)
        .map_err(|error| os("epoll_ctl", error))?;
    for descriptor in &announce.descriptors {
        poller
            .add(descriptor, ANNOUNCE)
            .map_err(|error| os("epoll_ctl", error))?;
    }
    let mut inputs: Vec<ThreadInput> = Vec::new();
    let mut next_token = FIRST_INPUT;

    // The first listing: the announcements read until a quiet look are those of the ports it
    // lists. Until a look succeeds, the retry timer asks for another.
    let first = {
        let AnnounceClient {
            client, reports, ..
        } = &mut announce;
        reports.first_report(
            || AnnounceClient::read_announcements(client),
            || look(client, |id| shared.is_own(id)),
        )
    };
    if let Some(report) = first {
        context.list(report);
    }

    loop {
        if context.is_closed() {
            return Ok(());
        }
        for mut input in shared.take_pending() {
            input.token = next_token;
            next_token += 1;
            let added = input
                .descriptors
                .iter()
                .try_for_each(|descriptor| poller.add(descriptor, input.token));
            match added {
                Ok(()) => inputs.push(input),
                Err(error) => {
                    input.sink.fail(os("epoll_ctl", error));
                }
            }
        }
        let mut at = 0;
        while at < inputs.len() {
            if inputs[at].sink.is_closed() {
                let input = inputs.swap_remove(at);
                for descriptor in &input.descriptors {
                    poller.remove(descriptor);
                }
            } else {
                at += 1;
            }
        }

        let buffered = inputs.iter().any(|input| input.buffered);
        let retry = announce.reports.retry_after();
        let timeout = if buffered {
            Some(Duration::ZERO)
        } else {
            retry
        };
        let mut woken = false;
        let mut found = false;
        let mut announced = Readiness::Idle;
        for (token, readiness) in poller
            .wait(timeout)
            .map_err(|error| os("epoll_wait", error))?
        {
            found = true;
            match token {
                WAKE => woken = true,
                ANNOUNCE => announced = announced.worse(readiness),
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
        if context.is_closed() {
            return Ok(());
        }

        match announced {
            Readiness::Broken => {
                return Err(Error::os(
                    "epoll_wait",
                    None,
                    std::io::Error::other("the descriptor of the sequencer's announce port failed"),
                ));
            }
            Readiness::Ready => look_again(context, shared, &mut announce, true),
            Readiness::Idle if !found && !buffered && retry.is_some() => {
                look_again(context, shared, &mut announce, false);
            }
            Readiness::Idle => {}
        }
        let mut delivered = false;
        for input in &mut inputs {
            let readiness = std::mem::replace(&mut input.readiness, Readiness::Idle);
            if readiness != Readiness::Idle || input.buffered {
                delivered |= input.read(MAX_READ_EVENTS);
            }
        }
        if delivered {
            context.notify();
        }
    }
}

/// One look at the ports and what it reports, after a wake that read the announce port
/// (`announced`) or a retry timer.
fn look_again(context: &Context, shared: &Shared, announce: &mut AnnounceClient, announced: bool) {
    let AnnounceClient {
        client, reports, ..
    } = announce;
    let first = if announced {
        AnnounceClient::read_announcements(client)
    } else {
        Default::default()
    };
    let report = reports.next_report(
        first,
        || AnnounceClient::read_announcements(client),
        || look(client, |id| shared.is_own(id)),
    );
    if let Some(report) = report {
        context.list(report);
    }
}
