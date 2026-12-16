//! Links over real UDP sockets on the loopback interface: what the tests of one concept share.

use crate::fixtures::{identity, note_on};
use crate::settings::builder;
use std::net::SocketAddr;
use std::num::{NonZeroU16, NonZeroUsize};
use std::ops::Deref;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use tutti_network_midi::authentication::Credentials;
use tutti_network_midi::config::{
    EventCapacity, IdleIntervalLimit, PendingTimeout, PingInterval, PingTimeout, RepeatTimeout,
};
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

/// The next event of `link` that `want` takes, skipping the others: it reads what is queued, then
/// waits for the hook.
pub(super) fn next_event<E: Role, T>(
    link: &Wired<E>,
    mut want: impl FnMut(&Event) -> Option<T>,
) -> T {
    loop {
        while let Some(arrival) = link.next_event() {
            if let Some(found) = want(&arrival.event) {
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

/// The session settings of an endpoint a test drives by hand, without a link.
///
/// # Panics
///
/// Never: every setting is within its type's range.
#[must_use]
pub(super) fn session_config() -> SessionConfig {
    SessionConfig::new(
        PingInterval::new(Duration::from_millis(2_000)).expect("within 1 ms to 1 h"),
        PingTimeout::new(Duration::from_millis(6_000)).expect("within 1 ms to 1 h"),
        RepeatTimeout::new(Duration::from_millis(5_000)).expect("within 1 ms to 1 h"),
        PendingTimeout::new(Duration::from_millis(60_000)).expect("within 1 ms to 1 h"),
        IdleIntervalLimit::new(Duration::from_millis(2_000)).expect("within 1 ms to 1 h"),
        NonZeroU16::new(256).unwrap(),
        NonZeroUsize::new(8).unwrap(),
    )
}

/// Yields until `done` is true, within the hang guard.
pub(super) fn wait_until(mut done: impl FnMut() -> bool) {
    let end = OsInstant::now() + HANG_GUARD;
    while !done() {
        assert!(OsInstant::now() < end, "no change within the hang guard");
        std::thread::yield_now();
    }
}
