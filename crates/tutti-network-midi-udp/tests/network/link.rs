//! Links over real UDP sockets on the loopback interface: what the tests of one concept share.

use crate::fixtures::{identity, note_on};
use crate::settings::builder;
use std::net::SocketAddr;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use tutti_network_midi::authentication::Credentials;
use tutti_network_midi::session::EndedBy;
use tutti_network_midi::{Client, EndpointIdentity, Event, Host, SessionConfig, bye, session};
use tutti_network_midi_udp::{Builder, NetworkLink, Role};
use tutti_ump::Instant;
use tutti_ump::reserved::MaybeReserved;
use tutti_units::Losses;
use web_time::Instant as OsInstant;

mod authentication;
mod client_host;
mod close;
mod queue;
mod session_reset;

/// A hang guard: a wait that ends in time never reaches it.
pub(super) const HANG_GUARD: Duration = Duration::from_secs(30);

/// A link and the channel its `notify` hook signals: a test waits on the hook and never sleeps.
pub(super) struct Wired<E: Role> {
    link: NetworkLink<E>,
    woken: Receiver<()>,
}

impl<E: Role> Deref for Wired<E> {
    type Target = NetworkLink<E>;
    fn deref(&self) -> &NetworkLink<E> {
        &self.link
    }
}

/// `builder` with a hook that signals the returned channel.
pub(super) fn wire(builder: Builder) -> (Builder, Receiver<()>) {
    let (wake, woken) = channel();
    let builder = builder.notify(move || {
        let _ = wake.send(());
    });
    (builder, woken)
}

/// The next event of `link` that `select` takes, skipping the others: it reads what is queued, then
/// waits for the hook.
pub(super) fn next_event<E: Role, T>(
    link: &Wired<E>,
    mut select: impl FnMut(&Event) -> Option<T>,
) -> T {
    loop {
        while let Some(arrival) = link.next_event() {
            if let Some(found) = select(&arrival.event) {
                return found;
            }
        }
        link.woken
            .recv_timeout(HANG_GUARD)
            .expect("no event within the hang guard");
    }
}

pub(super) fn established<E: Role>(peer: &Wired<E>) -> EndpointIdentity {
    next_event(peer, |e| match e {
        Event::Established { remote, .. } => Some(*remote),
        _ => None,
    })
}

/// The address a Host sees a link's UDP packets come from: its port, on the loopback address the
/// link's unspecified one routes through.
pub(super) fn seen_as<E: Role>(link: &NetworkLink<E>) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], link.local_addr().unwrap().port()))
}

/// A Host link on loopback that runs `builder`'s settings.
pub(super) fn host_with(builder: Builder, identity: EndpointIdentity) -> Wired<Host> {
    let (builder, woken) = wire(builder);
    let link = builder.host("127.0.0.1:0", identity).unwrap();
    Wired { link, woken }
}

/// A Host link on loopback that accepts every Invitation.
pub(super) fn host(identity: EndpointIdentity) -> Wired<Host> {
    host_with(builder().admit_all(), identity)
}

/// A Client link that has invited the Host at `host`.
pub(super) fn client(identity: EndpointIdentity, host: SocketAddr) -> Wired<Client> {
    let (builder, woken) = wire(builder());
    let link = builder.connect(host, identity).unwrap();
    Wired { link, woken }
}

/// Yields until `done` is true, within the hang guard.
pub(super) fn wait_until(mut done: impl FnMut() -> bool) {
    let end = OsInstant::now() + HANG_GUARD;
    while !done() {
        assert!(OsInstant::now() < end, "no change within the hang guard");
        std::thread::yield_now();
    }
}

/// A `notify` hook that panics once the returned switch is on: the one way a test can make a
/// link's thread fail.
fn failing_hook() -> (Arc<AtomicBool>, Builder) {
    let is_failing = Arc::new(AtomicBool::new(false));
    let switch = Arc::clone(&is_failing);
    let builder = builder().admit_all().notify(move || {
        assert!(!is_failing.load(Ordering::SeqCst), "the hook panics");
    });
    (switch, builder)
}

#[test]
fn a_client_that_failed_says_its_session_is_over_and_tells_the_host() {
    let host = host(identity("Host", "HOST-1"));
    let (is_failing, builder) = failing_hook();
    let link = builder
        .connect(seen_as(&host), identity("Client", "CLIENT-1"))
        .unwrap();
    wait_until(|| link.state() == session::State::EstablishedSession);
    established(&host);

    is_failing.store(true, Ordering::SeqCst);
    // Something arrives, so the hook is called.
    host.send(host.sessions()[0], &[note_on(60)]).unwrap();
    wait_until(|| link.error().is_some());
    assert!(link.is_closed());
    assert!(link.send(&[note_on(60)]).is_err());
    assert_eq!(
        (link.state(), link.remote()),
        (session::State::Idle, None),
        "{:?}",
        link.error()
    );
    // Its Bye reached the Host, which would else wait for its own timeout.
    wait_until(|| host.session_count() == 0);
}

#[test]
fn a_host_that_failed_says_it_has_no_session() {
    let (is_failing, builder) = failing_hook();
    let host = builder
        .host("127.0.0.1:0", identity("Host", "HOST-1"))
        .unwrap();
    let link = client(identity("Client", "CLIENT-1"), host.local_addr().unwrap());
    wait_until(|| link.state() == session::State::EstablishedSession);
    wait_until(|| host.session_count() == 1);
    let peer = host.sessions()[0];
    wait_until(|| host.state(peer) == session::State::EstablishedSession);

    is_failing.store(true, Ordering::SeqCst);
    link.send(&[note_on(60)]).unwrap();
    wait_until(|| host.error().is_some());
    assert_eq!(host.state(peer), session::State::Idle);
    assert_eq!((host.session_count(), host.sessions()), (0, Vec::new()));
    wait_until(|| link.state() == session::State::Idle);
}
