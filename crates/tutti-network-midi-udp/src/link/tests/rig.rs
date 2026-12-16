use std::net::UdpSocket;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tutti_network_midi::Event;

use super::super::state::{Settings, Waits};
use super::super::{Clock, Notify};
use super::{EVENTS, Probe, SCHEDULED};
use crate::NetworkLink;

/// The most the test threads block in one read.
pub(super) const MAX_WAIT: Duration = Duration::from_millis(100);

/// The least the test threads block in one read.
pub(super) const MIN_WAIT: Duration = Duration::from_millis(1);

/// A hang guard: a wait that ends in time never reaches it.
pub(super) const HANG_GUARD: Duration = Duration::from_secs(30);

/// A wait so long that a thread still in it after the guard of a test was never woken.
pub(super) const A_MINUTE: Duration = Duration::from_secs(60);

/// A link over a [`Probe`] with its thread running, and the channel its `notify` hook signals.
pub(super) struct Rig {
    pub(super) link: NetworkLink<Probe>,
    /// One token for each call of the hook.
    pub(super) woken: Receiver<()>,
    /// The name of the thread each call of the hook ran on.
    pub(super) threads: Arc<Mutex<Vec<Option<String>>>>,
}

impl Rig {
    /// Binds a link over `endpoint` on loopback and starts its thread.
    pub(super) fn new(endpoint: Probe, max_wait: Duration) -> Self {
        let (wake, woken) = channel();
        let threads = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&threads);
        let notify = Notify(Arc::new(move || {
            seen.lock()
                .unwrap()
                .push(std::thread::current().name().map(str::to_owned));
            let _ = wake.send(());
        }));
        let link = NetworkLink::over(
            UdpSocket::bind("127.0.0.1:0").unwrap(),
            Clock::new(),
            endpoint,
            Settings {
                waits: Waits {
                    max: max_wait,
                    min: MIN_WAIT,
                },
                scheduled_capacity: SCHEDULED,
                event_capacity: EVENTS,
                notify: Some(notify),
            },
        )
        .start()
        .unwrap();
        Self {
            link,
            woken,
            threads,
        }
    }

    /// Waits for the next call of the hook within the hang guard.
    pub(super) fn woken(&self) {
        self.woken
            .recv_timeout(HANG_GUARD)
            .expect("no wake-up within the hang guard");
    }

    /// The next event that `want` takes, skipping the others: it reads what is queued, then
    /// waits for the hook, and never sleeps.
    pub(super) fn wait_for<T>(&self, mut want: impl FnMut(&Event) -> Option<T>) -> T {
        loop {
            while let Some(arrival) = self.link.next_event() {
                if let Some(found) = want(&arrival.event) {
                    return found;
                }
            }
            self.woken();
        }
    }
}

/// Ends the Session of the probe when dropped, so a test that fails while a `close` waits on that
/// Session lets the `close` return instead of hanging the test.
pub(super) struct ReleaseSession<'a>(pub(super) &'a Rig);

impl Drop for ReleaseSession<'_> {
    fn drop(&mut self) {
        self.0.link.shared.lock().endpoint.session = None;
    }
}

/// Waits, with the hang guard, until `done` is true, yielding between looks.
pub(super) fn until(mut done: impl FnMut() -> bool) {
    let end = web_time::Instant::now() + HANG_GUARD;
    while !done() {
        assert!(
            web_time::Instant::now() < end,
            "no change within the hang guard"
        );
        std::thread::yield_now();
    }
}

pub(super) fn session_reset_peer(event: &Event) -> Option<std::net::SocketAddr> {
    match event {
        Event::SessionReset { peer } => Some(*peer),
        _ => None,
    }
}
