//! What the suites share: a client with a hook that wakes the test, peers, and the limit on how
//! many tests run at once.
//!
//! # The limit
//!
//! The sequencer has 64 dynamic client slots (numbers 128 to 191), shared by every program on the
//! machine, and a client that finds none fails to open with `-ENOMEM`. A test opens at most 8:
//! its own client (the announce client), a peer or two, a device, the client's input or output, an
//! Endpoint, and a looker or announcements client. [`slot`] lets [`SLOTS`] tests run at once
//! whatever runs them, `cargo test` (a thread per test, all at once) or `cargo nextest` (a process
//! per test, which `.config/nextest.toml`'s test group limits the same way, since a count in one
//! process cannot see another's). `4 tests * 8 clients = 32`, which leaves half the 64 slots to
//! the programs of the machine and to the other test binaries.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use tutti_alsa::{Address, Client as Peer, ClientId, Event as PeerEvent, PortCaps};
use tutti_alsa::{EndpointInfo, FunctionBlockInfo, PortId, PortType, UmpVersion};
use tutti_midi_os::tutti_ump::discovery::Protocols;
use tutti_midi_os::tutti_ump::function_block::{
    Count, Direction, GroupsSpanned, Info, Number, UserInterfaceHint,
};
use tutti_midi_os::tutti_ump::reserved::MaybeReserved;
use tutti_midi_os::tutti_ump::stream::{self, Protocol};
use tutti_midi_os::tutti_ump::sysex8::MaxStreams;
use tutti_midi_os::tutti_ump::{Group, Ump};
use tutti_midi_os::{Builder, Client, Event, Port};

/// How many tests may hold a [`slot`] at once: four, which is 32 of the 64 slots at 8 clients each.
const SLOTS: usize = 4;

/// The tests that hold a slot now, and the tests that wait for one.
static TAKEN: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// The place of a test among the [`SLOTS`]: kept until it drops.
pub(crate) struct Slot;

/// Waits until fewer than [`SLOTS`] tests hold a slot, and takes one. Every test takes one first.
pub(crate) fn slot() -> Slot {
    let (taken, changed) = &TAKEN;
    let mut taken = taken.lock().unwrap_or_else(PoisonError::into_inner);
    while *taken >= SLOTS {
        taken = changed.wait(taken).unwrap_or_else(PoisonError::into_inner);
    }
    *taken += 1;
    Slot
}

impl Drop for Slot {
    fn drop(&mut self) {
        let (taken, changed) = &TAKEN;
        *taken.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        changed.notify_one();
    }
}

/// A bound that only guards a hang: an event the test waits for comes at once.
pub(crate) const HANG_GUARD: Duration = Duration::from_secs(30);

/// What a port another client can read from allows.
pub(crate) fn source() -> PortCaps {
    PortCaps::READ | PortCaps::SUBS_READ
}

/// What a port another client can write to allows.
pub(crate) fn sink() -> PortCaps {
    PortCaps::WRITE | PortCaps::SUBS_WRITE
}

/// A port another client can read from and write to.
pub(crate) fn duplex() -> PortCaps {
    source() | sink()
}

/// A name no other test or process shares.
pub(crate) fn unique(tag: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "tmo-{}-{}-{tag}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// A client of this crate whose hook wakes the test.
pub(crate) struct Rig {
    pub(crate) client: Client,
    pub(crate) name: String,
    woken: mpsc::Receiver<()>,
}

impl Rig {
    pub(crate) fn open(tag: &str) -> Self {
        Self::with(tag, |builder| builder)
    }

    pub(crate) fn with(tag: &str, configure: impl FnOnce(Builder) -> Builder) -> Self {
        let name = unique(tag);
        let (wake, woken) = mpsc::sync_channel(1);
        let builder = Builder::new().name(&name).notify(move || {
            let _ = wake.try_send(());
        });
        let client = configure(builder).open().expect("a client opens");
        Self {
            client,
            name,
            woken,
        }
    }

    /// Waits for the hook: the thread queued something. A token is left by a push that came
    /// after the last wait, so nothing is missed between a read and the next wait.
    pub(crate) fn wait(&self) {
        self.woken
            .recv_timeout(HANG_GUARD)
            .expect("the hook is called within the hang guard");
    }

    /// Reads events until `want` takes one; events about other clients (the machine has its own)
    /// pass by.
    pub(crate) fn until<T>(&self, mut want: impl FnMut(Event) -> Option<T>) -> T {
        loop {
            while let Some(event) = self.client.next_event() {
                if let Some(found) = want(event) {
                    return found;
                }
            }
            self.wait();
        }
    }

    /// The first listing, then the port named `name`.
    pub(crate) fn listed(&self, name: &str) -> Port {
        loop {
            if let Some(port) = self
                .client
                .ports()
                .into_iter()
                .find(|port| port.name == name)
            {
                return port;
            }
            self.wait();
        }
    }

    /// The first port of the list `want` takes, waiting for it to be listed.
    pub(crate) fn listed_where(&self, mut want: impl FnMut(&Port) -> bool) -> Port {
        loop {
            if let Some(port) = self.client.ports().into_iter().find(&mut want) {
                return port;
            }
            self.wait();
        }
    }

    /// Waits until `done` holds, reading nothing: for a reading another handle takes.
    pub(crate) fn until_true(&self, mut done: impl FnMut() -> bool) {
        while !done() {
            self.wait();
        }
    }
}

/// An application of the sequencer with one port, as a device or another program is.
pub(crate) struct Device {
    pub(crate) client: Peer,
    pub(crate) port: PortId,
    pub(crate) name: String,
}

impl Device {
    /// A UMP client delivered `version` with a port of `caps`. It has no UMP Endpoint record, so
    /// this crate takes it for a MIDI 1.0 port.
    pub(crate) fn ump(tag: &str, version: UmpVersion, caps: PortCaps) -> Self {
        let name = unique(tag);
        let client = Peer::open(&name, version).expect("a UMP client");
        Self::with_port(client, name, caps)
    }

    /// A legacy (MIDI 1.0 byte event) client with a port of `caps`.
    pub(crate) fn legacy(tag: &str, caps: PortCaps) -> Self {
        let name = unique(tag);
        let client = Peer::open_legacy(&name).expect("a legacy client");
        Self::with_port(client, name, caps)
    }

    pub(crate) fn with_port(client: Peer, name: String, caps: PortCaps) -> Self {
        let port = client
            .open_port("port", caps, PortType::MIDI_GENERIC | PortType::APPLICATION)
            .expect("a port");
        Self { client, port, name }
    }

    /// The name this crate lists the device's port under.
    pub(crate) fn listed_as(&self) -> String {
        format!("{}: port", self.name)
    }

    pub(crate) fn address(&self) -> Address {
        Address::new(self.client.id(), self.port)
    }
}

/// Waits until a descriptor of `client` is readable.
pub(crate) fn wait_input(client: &Peer) -> bool {
    let descriptors = client.input_descriptors().expect("the descriptors");
    let mut polls: Vec<_> = descriptors
        .iter()
        .map(|descriptor| PollFd::new(descriptor, PollFlags::IN))
        .collect();
    let timeout = Timespec {
        tv_sec: i64::try_from(HANG_GUARD.as_secs()).expect("seconds"),
        tv_nsec: 0,
    };
    loop {
        match poll(&mut polls, Some(&timeout)) {
            Ok(ready) => return ready > 0,
            Err(rustix::io::Errno::INTR) => {}
            Err(errno) => panic!("poll: {errno}"),
        }
    }
}

/// The UMP packet the peer reads next. It waits only once a read finds the client empty: a read
/// takes everything the kernel had, which alsa-lib holds.
pub(crate) fn next_ump(client: &Peer) -> Ump {
    loop {
        match client.read_event().expect("a read") {
            Some(PeerEvent::Ump { ump, .. }) => return ump,
            Some(_) => {}
            None => assert!(wait_input(client), "no packet reached the peer"),
        }
    }
}

/// Every UMP packet the peer's client holds now.
pub(crate) fn umps_in_the_queue(client: &Peer) -> Vec<Ump> {
    let mut umps = Vec::new();
    while let Some(event) = client.read_event().expect("a read") {
        if let PeerEvent::Ump { ump, .. } = event {
            umps.push(ump);
        }
    }
    umps
}

/// A client that reads the system announcements, to wait for a client to exit.
pub(crate) struct Announcements {
    client: Peer,
}

impl Announcements {
    pub(crate) fn open() -> Self {
        let client = Peer::open(&unique("announce"), UmpVersion::Midi2).expect("a client");
        let port = client
            .open_port("announce", PortCaps::WRITE, PortType::APPLICATION)
            .expect("a port");
        client
            .connect_from(port, Address::ANNOUNCE)
            .expect("a subscription to the announce port");
        Self { client }
    }

    /// Reads the announcements until `done` holds. A client that exits is announced after it is
    /// gone, so a condition about the clients is true once its announcement is read; the check
    /// follows each read of everything queued, so no announcement is missed.
    pub(crate) fn until(&self, mut done: impl FnMut() -> bool) {
        loop {
            while self.client.read_event().expect("a read").is_some() {}
            if done() {
                return;
            }
            assert!(
                wait_input(&self.client),
                "the clients never changed as expected"
            );
        }
    }
}

/// The ids of the sequencer clients named with `prefix`.
pub(crate) fn clients_named(looker: &Peer, prefix: &str) -> Vec<ClientId> {
    looker
        .clients()
        .expect("the client query")
        .map(|client| client.expect("a client"))
        .filter(|client| client.name.starts_with(prefix))
        .map(|client| client.id)
        .collect()
}

pub(crate) const fn midi1_note_on() -> Ump {
    // MIDI 1.0 Channel Voice, group 1, Note On, channel 1, key 60, velocity 100 (M2-104 7.3).
    Ump::masked([0x2090_3C64, 0, 0, 0])
}

pub(crate) const fn midi1_note_off() -> Ump {
    Ump::masked([0x2080_3C00, 0, 0, 0])
}

pub(crate) const fn midi2_note_on() -> Ump {
    // MIDI 2.0 Channel Voice Note On, key 60, velocity 0xC000 (M2-104 7.4).
    Ump::masked([0x4090_3C00, 0xC000_0000, 0, 0])
}

/// The UMP Endpoint record of a client named `name`: one bidirectional block over Groups 1 and 2,
/// in `protocol`.
pub(crate) fn endpoint_record(name: &str, protocol: Protocol) -> EndpointInfo {
    EndpointInfo {
        protocol: MaybeReserved::Value(protocol),
        info: stream::EndpointInfo {
            version: stream::UmpVersion { major: 1, minor: 1 },
            static_function_blocks: true,
            number_of_function_blocks: MaybeReserved::Value(Count::new(1).unwrap()),
            protocols: Some(Protocols::Both),
            rx_jr: false,
            tx_jr: false,
        },
        name: Some(name.to_owned()),
        device: None,
        instance: None,
        blocks: vec![FunctionBlockInfo {
            info: Info {
                active: true,
                number: MaybeReserved::Value(Number::new(0).unwrap()),
                direction: MaybeReserved::Value(Direction::Bidirectional),
                user_interface_hint: UserInterfaceHint::Both,
                midi1: None,
                first_group: MaybeReserved::Value(Group::new(0).unwrap()),
                groups_spanned: MaybeReserved::Value(GroupsSpanned::new(2).unwrap()),
                midi_ci_version: None,
                max_sysex8_streams: MaxStreams::new(0),
            },
            name: Some("Keys".to_owned()),
        }],
    }
}

/// A UMP client with an Endpoint record in `protocol`, and a port `out` another client can read.
pub(crate) struct EndpointPeer {
    pub(crate) client: Peer,
    pub(crate) name: String,
    pub(crate) out: PortId,
}

/// A client that has published an Endpoint in `protocol`.
pub(crate) fn endpoint_peer(tag: &str, protocol: Protocol) -> EndpointPeer {
    let name = unique(tag);
    let client = Peer::open(&name, UmpVersion::Midi2).expect("a UMP client");
    client
        .create_ump_endpoint(
            &endpoint_record(&name, protocol),
            GroupsSpanned::new(2).unwrap(),
        )
        .expect("an Endpoint");
    let out = client
        .open_port(
            "out",
            source(),
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .expect("a port");
    EndpointPeer { client, name, out }
}
