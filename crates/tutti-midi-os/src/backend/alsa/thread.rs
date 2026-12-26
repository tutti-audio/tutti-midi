//! The thread's loop: lists the ports, then waits on the wake socket, the announce client and every
//! input, and reads what is ready, until the client is closed.
//!
//! A wake takes no memory of its own: the descriptors are waited on through one epoll object and
//! one buffer, both made when the thread starts, so delivering what an input receives allocates
//! nothing. Listing the ports does.
//!
//! Every wake is bounded: the announce client's read takes at most 4096 events, and each input's at
//! most [`MAX_READ_EVENTS`]. What is left in alsa-lib's own buffer is read at the next turn, which
//! waits for nothing.

use std::os::unix::net::UnixStream;
use std::time::Duration;

use super::announce::{AnnounceClient, Announcements};
use super::client::{Shared, ThreadState};
use super::input::{MAX_READ_EVENTS, ThreadInput};
use super::listing::list_ports;
use super::poll::{ANNOUNCE, FIRST_INPUT, Poller, Readiness, WAKE, drain_wake};
use crate::Error;
use crate::custom::Context;

/// The thread's body.
///
/// # Errors
///
/// What ends the client: a failed wait or a failed descriptor of the announce client.
pub(super) fn run(context: &Context, shared: &Shared, state: ThreadState) -> Result<(), Error> {
    let (announce, wake, own) = state.into_parts();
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
    let os_error = Error::from_io;
    let mut poller = Poller::new().map_err(|error| os_error("epoll_create", error))?;
    poller
        .add(wake, WAKE)
        .map_err(|error| os_error("epoll_ctl", error))?;
    for descriptor in &announce.descriptors {
        poller
            .add(descriptor, ANNOUNCE)
            .map_err(|error| os_error("epoll_ctl", error))?;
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
            || list_ports(client, |id| shared.is_own(id)),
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
            match input.add_to(&poller) {
                Ok(()) => inputs.push(input),
                Err(error) => {
                    input.sink.fail(os_error("epoll_ctl", error));
                }
            }
        }
        for input in inputs.extract_if(.., |input| input.sink.is_closed()) {
            input.remove_from(&poller);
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
            .map_err(|error| os_error("epoll_wait", error))?
        {
            found = true;
            match token {
                WAKE => woken = true,
                ANNOUNCE => announced = announced.max(readiness),
                token => {
                    if let Some(input) = inputs.iter_mut().find(|input| input.token == token) {
                        input.readiness = input.readiness.max(readiness);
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
                return Err(Error::from_os_call(
                    "epoll_wait",
                    None,
                    std::io::Error::other("the descriptor of the sequencer's announce port failed"),
                ));
            }
            Readiness::Ready => {
                let read = AnnounceClient::read_announcements(&announce.client);
                relist(context, shared, &mut announce, read);
            }
            Readiness::Idle if !found && !buffered && retry.is_some() => {
                relist(context, shared, &mut announce, Announcements::default());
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

/// One look at the ports and what it reports. `first` is what the wake read from the announce port:
/// nothing for a retry timer.
fn relist(context: &Context, shared: &Shared, announce: &mut AnnounceClient, first: Announcements) {
    let AnnounceClient {
        client, reports, ..
    } = announce;
    let report = reports.next_report(
        first,
        || AnnounceClient::read_announcements(client),
        || list_ports(client, |id| shared.is_own(id)),
    );
    if let Some(report) = report {
        context.list(report);
    }
}
