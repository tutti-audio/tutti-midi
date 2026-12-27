//! What the suites share: a loopback pair, a client whose hook wakes the test, and the bound on how
//! many tests run at once.

#![allow(
    dead_code,
    reason = "each suite uses the part of this it needs, and a build of one suite leaves the other's unused"
)]

use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use tutti_midi_os::Backend;
use tutti_midi_os::tutti_ump::midi1::channel_voice::{self, NoteNumber};
use tutti_midi_os::tutti_ump::midi1::{MidiChannel, U7};
use tutti_midi_os::tutti_ump::{Message, Ump};
use tutti_midi_os::{Builder, Client, Event, Port};

/// A bound that only guards a hang: an event the test waits for comes at once.
pub(crate) const HANG_GUARD: Duration = Duration::from_secs(30);

/// How often the client lists winmm's ports: short, so a test does not wait a second for a pair.
pub(crate) const LIST_INTERVAL: Duration = Duration::from_millis(50);

/// Whether a test holds the one place.
static IN_USE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// The place of a test among the tests of the binary: one at a time, kept until it drops.
pub(crate) struct Slot;

/// Waits until no other test holds the place, and takes it. Every test takes it first.
pub(crate) fn slot() -> Slot {
    let (taken, changed) = &IN_USE;
    let mut taken = taken.lock().unwrap_or_else(PoisonError::into_inner);
    while *taken {
        taken = changed.wait(taken).unwrap_or_else(PoisonError::into_inner);
    }
    *taken = true;
    Slot
}

impl Drop for Slot {
    fn drop(&mut self) {
        let (taken, changed) = &IN_USE;
        *taken.lock().unwrap_or_else(PoisonError::into_inner) = false;
        changed.notify_one();
    }
}

/// A name no other test or process shares, and short enough for winmm, which keeps 31 characters.
pub(crate) fn unique(tag: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "tw{}n{}{tag}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Runs the service's `midi` tool with `args` and returns what it prints, or fails naming it.
fn run_midi(args: &[&str]) -> String {
    let out = Command::new("midi")
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("the `midi` tool of Windows MIDI Services runs: {error}"));
    assert!(out.status.success(), "midi {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A loopback pair the service made for a test, removed on drop: what is sent to one end arrives at
/// the other.
pub(crate) struct Pair {
    association: String,
    /// The name of one end.
    pub(crate) first_name: String,
    /// The name of the other.
    pub(crate) second_name: String,
}

impl Pair {
    /// Makes a pair named for this process and `tag`.
    pub(crate) fn new(tag: &str) -> Self {
        let root = unique(tag);
        let (first_name, second_name) = (format!("{root}a"), format!("{root}b"));
        let out = run_midi(&[
            "loopback",
            "create",
            "--name-a",
            &first_name,
            "--name-b",
            &second_name,
        ]);
        let association = out
            .lines()
            .find(|line| line.contains("Association Id"))
            .and_then(|line| line.split_whitespace().last())
            .unwrap_or_else(|| panic!("the tool names the association: {out}"))
            .to_owned();
        Self {
            association,
            first_name,
            second_name,
        }
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        run_midi(&["loopback", "remove", "--association-id", &self.association]);
    }
}

/// Runs `sc.exe` with `args` and returns what it prints, or fails naming it.
fn run_sc(args: &[&str]) -> String {
    let out = Command::new("sc.exe")
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("`sc.exe` runs: {error}"));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Whether Windows MIDI Services' service (`midisrv`) is in `state` (`RUNNING`, `STOPPED`).
pub(crate) fn service_is(state: &str) -> bool {
    run_sc(&["query", "midisrv"])
        .lines()
        .any(|line| line.contains("STATE") && line.contains(state))
}

/// The service, stopped for a test, and started again when it drops.
pub(crate) struct ServiceStopped;

/// Reads the service's state until it is `state`, which the hang guard bounds: the service has no
/// event for it. `again` is run before each read.
fn wait_for_service(state: &str, mut again: impl FnMut()) {
    // The service takes thirty seconds and more to stop, on some stops, where it was measured.
    let guard = HANG_GUARD * 4;
    let start = std::time::Instant::now();
    loop {
        again();
        if service_is(state) {
            return;
        }
        assert!(start.elapsed() < guard, "the service is {state}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl ServiceStopped {
    /// Stops the service, once it is running (a service that is starting cannot be stopped), and
    /// returns when it is stopped.
    pub(crate) fn new() -> Self {
        // Made first, so the service is started again whatever happens below.
        let stopped = Self;
        wait_for_service("RUNNING", || {});
        // Asked once while it runs: a request made while it is stopping does not hasten it.
        run_sc(&["stop", "midisrv"]);
        wait_for_service("STOPPED", || {
            if service_is("RUNNING") {
                run_sc(&["stop", "midisrv"]);
            }
        });
        stopped
    }
}

impl Drop for ServiceStopped {
    /// Starts the service again, and returns when it is running, so the next test finds it so.
    fn drop(&mut self) {
        run_sc(&["start", "midisrv"]);
        wait_for_service("RUNNING", || {});
    }
}

/// What the hook of a client signals, for the test that waits on it.
pub(crate) struct Woken(mpsc::Receiver<()>);

impl Woken {
    /// Waits for the hook: the crate queued something. A token is left by a push that came after
    /// the last wait, so nothing is missed between a read and the next wait.
    pub(crate) fn wait(&self) {
        self.0
            .recv_timeout(HANG_GUARD)
            .expect("the hook is called within the hang guard");
    }
}

/// A client of this crate whose hook wakes the test.
pub(crate) struct Rig {
    pub(crate) client: Client,
    woken: Woken,
    calls: Arc<AtomicUsize>,
}

impl Rig {
    /// A client of `api`, opened with `configure` applied to its builder.
    pub(crate) fn with(
        api: Backend,
        tag: &str,
        configure: impl FnOnce(Builder) -> Builder,
    ) -> Self {
        let (wake, woken) = mpsc::sync_channel(1);
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let builder = Builder::new()
            .name(&unique(tag))
            .list_interval(LIST_INTERVAL)
            .backend(api)
            .notify(move || {
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = wake.try_send(());
            });
        let client = configure(builder).open().expect("a client opens");
        Self {
            client,
            woken: Woken(woken),
            calls,
        }
    }

    /// How many times the hook has been called.
    pub(crate) fn hook_calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    /// The client, and what its hook signals, apart.
    pub(crate) fn split(self) -> (Client, Woken) {
        (self.client, self.woken)
    }

    pub(crate) fn open(api: Backend, tag: &str) -> Self {
        Self::with(api, tag, |builder| builder)
    }

    /// Waits for the hook.
    pub(crate) fn wait(&self) {
        self.woken.wait();
    }

    /// Reads events until `select` takes one; events about other ports (the machine has its own) pass
    /// by.
    pub(crate) fn wait_for_event<T>(&self, mut select: impl FnMut(Event) -> Option<T>) -> T {
        loop {
            while let Some(event) = self.client.next_event() {
                if let Some(found) = select(event) {
                    return found;
                }
            }
            self.wait();
        }
    }

    /// Waits for the first listing to be complete, reading the events that come before it.
    pub(crate) fn ready(&self) {
        self.wait_for_event(|event| matches!(event, Event::Ready).then_some(()));
    }

    /// The first port of the list `is_match` takes, waiting for it to be listed.
    pub(crate) fn listed_where(&self, mut is_match: impl FnMut(&Port) -> bool) -> Port {
        loop {
            if let Some(port) = self.client.ports().into_iter().find(&mut is_match) {
                return port;
            }
            self.wait();
        }
    }

    /// The port whose name contains `name`, of the direction `is_match` takes.
    pub(crate) fn port(&self, name: &str, is_match: impl Fn(&Port) -> bool) -> Port {
        self.listed_where(|port| port.name.contains(name) && is_match(port))
    }

    /// Waits until `done` holds, reading nothing: for a reading another handle takes.
    pub(crate) fn wait_until(&self, mut done: impl FnMut() -> bool) {
        while !done() {
            self.wait();
        }
    }
}

/// A MIDI 1.0 Note On, channel 1, key 60, velocity 100 (M2-104 7.3).
pub(crate) fn note_on() -> Ump {
    note(60)
}

/// A MIDI 1.0 Note On with key `key`.
pub(crate) fn note(key: u32) -> Ump {
    let note = NoteNumber::new(u8::try_from(key).expect("a key")).expect("a note number");
    let velocity = U7::new(100).expect("seven bits");
    let voice = channel_voice::Message::note_on(note, velocity);
    Ump::from(Message::midi1(MidiChannel::MIN, voice))
}
