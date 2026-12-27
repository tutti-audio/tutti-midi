//! What the cases share: the client with a hook that wakes the case, the peer processes, and the
//! answer to nextest's command line.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::{Backend, Builder, Client, Event, Port};

/// A bound that only guards a hang: an event the case waits for comes at once.
pub(crate) const HANG_GUARD: Duration = Duration::from_secs(30);

/// A name no other case or process shares.
pub(crate) fn unique(tag: &str) -> String {
    format!("tmo-{}-{tag}", std::process::id())
}

/// A client whose hook wakes the case.
pub(crate) struct Rig {
    pub(crate) client: Client,
    woken: Receiver<()>,
}

impl Rig {
    /// A Core MIDI client with `configure` applied to its builder.
    pub(crate) fn with(tag: &str, configure: impl FnOnce(Builder) -> Builder) -> Self {
        let (wake, woken) = mpsc::sync_channel(1);
        let builder = Builder::new()
            .backend(Backend::CoreMidi)
            .name(&unique(tag))
            .notify(move || {
                let _ = wake.try_send(());
            });
        let client = configure(builder).open().expect("a client opens");
        Self { client, woken }
    }

    pub(crate) fn open(tag: &str) -> Self {
        Self::with(tag, |builder| builder)
    }

    /// Waits for the hook.
    pub(crate) fn wait(&self) {
        match self.woken.recv_timeout(HANG_GUARD) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout) => panic!("the hook is called within the hang guard"),
            Err(RecvTimeoutError::Disconnected) => panic!("the hook is gone"),
        }
    }

    /// Reads events until `select` takes one, waiting for the hook between reads.
    pub(crate) fn wait_for_event<T>(&self, mut select: impl FnMut(Event) -> Option<T>) -> T {
        loop {
            while let Some(event) = self.client.next_event() {
                if let Some(found) = select(event) {
                    return found;
                }
            }
            if let Some(error) = self.client.error() {
                panic!("the client ended: {error}");
            }
            self.wait();
        }
    }

    /// Waits for the first listing.
    pub(crate) fn ready(&self) {
        self.wait_for_event(|event| matches!(event, Event::Ready).then_some(()));
    }

    /// Waits until a port whose name contains `name` is listed, and returns it.
    pub(crate) fn listed(&self, name: &str) -> Port {
        loop {
            if let Some(port) = self
                .client
                .ports()
                .into_iter()
                .find(|port| port.name.contains(name))
            {
                return port;
            }
            while self.client.next_event().is_some() {}
            if let Some(error) = self.client.error() {
                panic!("the client ended: {error}");
            }
            self.wait();
        }
    }
}

/// A peer process with one virtual endpoint.
pub(crate) struct Peer {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
}

impl Peer {
    fn start(kind: &str, name: &str, protocol: Protocol) -> Self {
        let protocol = match protocol {
            Protocol::Midi1 => "1",
            _ => "2",
        };
        let mut child = Command::new(std::env::current_exe().expect("this binary"))
            .args(["--peer", kind, name, protocol])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("a peer starts");
        let stdin = child.stdin.take().expect("the peer's stdin");
        let stdout = child.stdout.take().expect("the peer's stdout");
        let (lines_in, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if lines_in.send(line).is_err() {
                    break;
                }
            }
        });
        let peer = Self {
            child,
            stdin,
            lines,
        };
        assert_eq!(peer.next_line(), "ready");
        peer
    }

    /// A peer with a virtual source in `protocol`.
    pub(crate) fn source(name: &str, protocol: Protocol) -> Self {
        Self::start("source", name, protocol)
    }

    /// A peer with a virtual destination in `protocol`.
    pub(crate) fn destination(name: &str, protocol: Protocol) -> Self {
        Self::start("destination", name, protocol)
    }

    /// A peer that reads the source whose name contains `name`.
    pub(crate) fn reader(name: &str) -> (Self, i32) {
        Self::start_other("reader", name)
    }

    /// A peer that writes to the destination whose name contains `name`.
    pub(crate) fn writer(name: &str) -> (Self, i32) {
        Self::start_other("writer", name)
    }

    fn start_other(kind: &str, name: &str) -> (Self, i32) {
        let mut child = Command::new(std::env::current_exe().expect("this binary"))
            .args(["--peer", kind, name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("a peer starts");
        let stdin = child.stdin.take().expect("the peer's stdin");
        let stdout = child.stdout.take().expect("the peer's stdout");
        let (lines_in, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if lines_in.send(line).is_err() {
                    break;
                }
            }
        });
        let peer = Self {
            child,
            stdin,
            lines,
        };
        let ready = peer.next_line();
        let id = ready
            .strip_prefix("ready ")
            .and_then(|id| id.parse().ok())
            .expect("the peer's unique id");
        (peer, id)
    }

    /// Has the source send the packet of `words` (hexadecimal).
    pub(crate) fn send(&mut self, words: &str) {
        writeln!(self.stdin, "send {words}").expect("the peer is alive");
        self.stdin.flush().expect("the peer is alive");
    }

    /// The next line the peer printed.
    pub(crate) fn next_line(&self) -> String {
        self.lines
            .recv_timeout(HANG_GUARD)
            .expect("the peer prints within the hang guard")
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Runs the cases `args` ask for, as libtest does: `--list`, or a case name (`--exact`), or all.
pub(crate) fn run_cases(args: &[String], cases: &[(&str, fn())]) {
    if args.iter().any(|arg| arg == "--list") {
        if !args.iter().any(|arg| arg == "--ignored") {
            for (name, _) in cases {
                println!("{name}: test");
            }
        }
        return;
    }
    let exact = args.iter().any(|arg| arg == "--exact");
    let filters: Vec<&str> = args
        .iter()
        .filter(|arg| !arg.starts_with('-'))
        .map(String::as_str)
        .collect();
    for (name, case) in cases {
        let chosen = filters.is_empty()
            || filters.iter().any(|filter| {
                if exact {
                    name == filter
                } else {
                    name.contains(filter)
                }
            });
        if chosen {
            case();
            println!("test {name} ... ok");
        }
    }
}
