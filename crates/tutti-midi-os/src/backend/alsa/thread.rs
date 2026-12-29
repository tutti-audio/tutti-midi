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
    let mut inputs = Inputs {
        list: Vec::new(),
        next_token: FIRST_INPUT,
    };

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
        inputs.take_pending(shared, &poller);
        for input in inputs.list.extract_if(.., |input| input.sink.is_closed()) {
            input.remove_from(&poller);
        }

        let buffered = inputs.list.iter().any(|input| input.buffered);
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
                    if let Some(input) = inputs.find(token) {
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

        let mut delivered = match announced {
            Readiness::Broken => {
                return Err(Error::from_os_call(
                    "epoll_wait",
                    None,
                    std::io::Error::other("the descriptor of the sequencer's announce port failed"),
                ));
            }
            Readiness::Ready => {
                let read = AnnounceClient::read_announcements(&announce.client);
                relist(context, shared, &mut announce, &poller, &mut inputs, read)
            }
            Readiness::Idle if !found && !buffered && retry.is_some() => {
                let read = Announcements::default();
                relist(context, shared, &mut announce, &poller, &mut inputs, read)
            }
            Readiness::Idle => false,
        };
        for input in &mut inputs.list {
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

/// The inputs the thread reads.
struct Inputs {
    list: Vec<ThreadInput>,
    next_token: u64,
}

impl Inputs {
    /// Takes the inputs that were opened since the last time, to be waited on.
    fn take_pending(&mut self, shared: &Shared, poller: &Poller) {
        for mut input in shared.take_pending() {
            input.token = self.next_token;
            self.next_token += 1;
            match input.add_to(poller) {
                Ok(()) => self.list.push(input),
                Err(error) => {
                    input.sink.fail(Error::from_io("epoll_ctl", error));
                }
            }
        }
    }

    fn find(&mut self, token: u64) -> Option<&mut ThreadInput> {
        self.list.iter_mut().find(|input| input.token == token)
    }
}

/// One look at the ports and what it reports. `first` is what the wake read from the announce port:
/// nothing for a retry timer. Returns whether an input was given anything.
///
/// The list closes the inputs of the ports that are gone, so what they sent before they went is
/// read first. The kernel queued it before it announced that they are gone.
fn relist(
    context: &Context,
    shared: &Shared,
    announce: &mut AnnounceClient,
    poller: &Poller,
    inputs: &mut Inputs,
    first: Announcements,
) -> bool {
    let AnnounceClient {
        client, reports, ..
    } = announce;
    let report = reports.next_report(
        first,
        || AnnounceClient::read_announcements(client),
        || list_ports(client, |id| shared.is_own(id)),
    );
    let mut delivered = false;
    if let Some(report) = report {
        // One that was just opened can have been sent something too.
        inputs.take_pending(shared, poller);
        for input in &mut inputs.list {
            delivered |= input.read(MAX_READ_EVENTS);
        }
        context.list(report);
    }
    delivered
}
