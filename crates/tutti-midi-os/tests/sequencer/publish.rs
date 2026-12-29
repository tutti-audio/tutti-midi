//! Publishing: a virtual Endpoint other applications see, read and write.

use std::path::Path;

use tutti_alsa::{Client as Peer, MidiVersion, PortCaps, PortType};
use tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
use tutti_midi_os::tutti_ump::Group;
use tutti_midi_os::tutti_ump::discovery::{Capabilities, Endpoint, Protocols};
use tutti_midi_os::tutti_ump::function_block::{Block, Direction, GroupRange, Number};
use tutti_midi_os::tutti_ump::midi1::device_inquiry::IdentityReply;
use tutti_midi_os::tutti_ump::reserved::MaybeReserved;
use tutti_midi_os::tutti_ump::stream::{EndpointName, Protocol};

use crate::support::{
    Announcements, Rig, clients_named, midi2_note_on, next_ump, sink, source, unique,
};
use tutti_midi_os::tutti_ump::function_block::GroupsSpanned;

fn main_thread() -> MainThreadMarker {
    // SAFETY: the sequencer's Endpoint needs no main thread, and no other code of these tests
    // takes a main-thread token.
    unsafe { MainThreadMarker::new_unchecked() }
}

/// An Endpoint of one bidirectional block over Groups 1 and 2.
fn endpoint(name: &str, protocol: Protocol) -> Endpoint {
    let groups = GroupRange::new(Group::MIN, GroupsSpanned::new(2).unwrap()).unwrap();
    Endpoint::builder(Capabilities::new(Protocols::Both), protocol)
        .identity(IdentityReply::MIDI2_NON_COMMERCIAL)
        .name(EndpointName::new(name).unwrap())
        .block(Block::new(Direction::Bidirectional, groups))
        .static_function_blocks()
        .build()
        .unwrap()
}

/// The Endpoint's client as another application sees it, and the address of its Endpoint port.
fn endpoint_client(looker: &Peer, name: &str) -> (tutti_alsa::ClientId, tutti_alsa::Address) {
    let [id] = clients_named(looker, name)[..] else {
        panic!("one client is named {name}");
    };
    let ports: Vec<_> = looker
        .ports(id)
        .expect("the port query")
        .map(|port| port.expect("a port"))
        .collect();
    let endpoint = ports
        .iter()
        .find(|port| port.caps.contains(PortCaps::UMP_ENDPOINT))
        .expect("an Endpoint port");
    (id, endpoint.address)
}

/// The peer sees the Endpoint's record: its protocol, its name and its blocks, and the Endpoint's
/// own client is not offered back in the list.
#[test]
fn a_published_endpoint_shows_its_blocks_to_a_peer() {
    let _slot = crate::support::slot();
    let rig = Rig::open("publish");
    let name = unique("published");
    let published = rig
        .client
        .publish(main_thread(), &endpoint(&name, Protocol::Midi2))
        .expect("an Endpoint");
    assert_eq!(published.protocol(), Protocol::Midi2);
    assert_eq!(published.blocks(), [Number::new(0).unwrap()]);

    let peer = Peer::open(&unique("peer"), MidiVersion::Midi2).expect("a peer");
    let (id, _) = endpoint_client(&peer, &name);
    let record = peer
        .endpoint_info(id)
        .expect("the record query")
        .expect("a record");
    assert_eq!(record.name.as_deref(), Some(name.as_str()));
    assert_eq!(record.blocks.len(), 1);
    assert_eq!(
        record.blocks[0].info.direction,
        MaybeReserved::Value(Direction::Bidirectional)
    );

    // Listed after the others had every chance to be: the Endpoint is not.
    let marker = crate::support::Device::legacy("marker", sink());
    rig.listed(&marker.listed_as());
    assert!(
        rig.client
            .ports()
            .iter()
            .all(|port| !port.name.contains(&name)),
        "{:#?}",
        rig.client.ports()
    );
}

/// An Endpoint has its Endpoint port and a port per Group up to the end of its last block, the
/// Groups between blocks included, and one Group's port when it has no block. Its record carries
/// the protocol in use, and no name for an Endpoint that has none.
#[test]
fn the_endpoint_has_a_port_for_every_group_to_the_end_of_its_last_block() {
    let _slot = crate::support::slot();
    let rig = Rig::open("publish");
    let groups = |first: u8, span: u8| {
        GroupRange::new(
            Group::new(first).unwrap(),
            GroupsSpanned::new(span).unwrap(),
        )
        .unwrap()
    };
    let peer = Peer::open(&unique("peer"), MidiVersion::Midi2).expect("a peer");
    // The application's other clients are named `name` or start with it: the Endpoint's is the one
    // with an Endpoint port.
    let ports_and_record = |name: &str| {
        let (id, ports) = peer
            .clients()
            .expect("the client query")
            .map(|client| client.expect("a client"))
            .filter(|client| client.name == name)
            .map(|client| {
                let ports: Vec<_> = peer
                    .ports(client.id)
                    .expect("the port query")
                    .map(|port| port.expect("a port"))
                    .collect();
                (client.id, ports)
            })
            .find(|(_, ports)| {
                ports
                    .iter()
                    .any(|port| port.caps.contains(PortCaps::UMP_ENDPOINT))
            })
            .expect("the Endpoint's client");
        let ports: Vec<u8> = ports.iter().map(|port| port.address.port().get()).collect();
        let record = peer
            .endpoint_info(id)
            .expect("the record query")
            .expect("a record");
        (ports, record)
    };

    let name = unique("gapped");
    let gapped = Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi2)
        .identity(IdentityReply::MIDI2_NON_COMMERCIAL)
        .name(EndpointName::new(&name).unwrap())
        .block(Block::new(Direction::Bidirectional, groups(0, 2)))
        .block(Block::new(Direction::Input, groups(5, 1)))
        .static_function_blocks()
        .build()
        .unwrap();
    let published = rig
        .client
        .publish(main_thread(), &gapped)
        .expect("an Endpoint");
    let (ports, _) = ports_and_record(&name);
    assert_eq!(ports, [0, 1, 2, 3, 4, 5, 6]);
    drop(published);

    // With no name of its own, the client is renamed to the application's.
    let bare = Endpoint::builder(Capabilities::new(Protocols::Midi1), Protocol::Midi1)
        .identity(IdentityReply::MIDI2_NON_COMMERCIAL)
        .build()
        .unwrap();
    let app = Rig::open("bare");
    let _published = app
        .client
        .publish(main_thread(), &bare)
        .expect("an Endpoint");
    let (ports, record) = ports_and_record(&app.name);
    assert_eq!(ports, [0, 1]);
    assert_eq!(record.protocol, Some(MaybeReserved::Value(Protocol::Midi1)));
    assert_eq!(record.name, None);
}

/// The Endpoint's port is its own address, which other applications subscribe to, and it is not
/// in the client's list.
#[test]
fn the_endpoints_port_is_its_own_address_and_is_not_listed() {
    let _slot = crate::support::slot();
    let rig = Rig::open("publish");
    let name = unique("published");
    let published = rig
        .client
        .publish(main_thread(), &endpoint(&name, Protocol::Midi2))
        .expect("an Endpoint");
    let peer = Peer::open(&unique("peer"), MidiVersion::Midi2).expect("a peer");
    let (_, address) = endpoint_client(&peer, &name);
    assert_eq!(u64::from(published.port()), u64::from(address));
    let marker = crate::support::Device::legacy("marker", sink());
    rig.listed(&marker.listed_as());
    assert!(
        rig.client
            .ports()
            .iter()
            .all(|port| port.id != published.port())
    );
}

/// What a peer writes to the Endpoint arrives, as the peer sent it.
#[test]
fn what_a_peer_writes_to_the_endpoint_arrives() {
    let _slot = crate::support::slot();
    let rig = Rig::open("publish");
    let name = unique("published");
    let published = rig
        .client
        .publish(main_thread(), &endpoint(&name, Protocol::Midi2))
        .expect("an Endpoint");
    assert!(published.next_event().is_none(), "next_event never waits");

    let peer = Peer::open(&unique("peer"), MidiVersion::Midi2).expect("a peer");
    let (_, address) = endpoint_client(&peer, &name);
    let out = peer
        .open_port(
            "out",
            source(),
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .expect("a port");
    peer.connect_to(out, address)
        .expect("a subscription to the Endpoint");
    peer.send_to_subscribers(out, &midi2_note_on())
        .expect("a send");
    let arrival = loop {
        match published.next_event() {
            Some(arrival) => break arrival,
            None => rig.wait(),
        }
    };
    assert_eq!(arrival.ump, midi2_note_on());
    assert!(arrival.arrived_at <= rig.client.now());
}

/// What the Endpoint sends reaches a peer subscribed to it.
#[test]
fn what_the_endpoint_sends_reaches_a_subscriber() {
    let _slot = crate::support::slot();
    let rig = Rig::open("publish");
    let name = unique("published");
    let published = rig
        .client
        .publish(main_thread(), &endpoint(&name, Protocol::Midi2))
        .expect("an Endpoint");

    let peer = Peer::open(&unique("peer"), MidiVersion::Midi2).expect("a peer");
    let (_, address) = endpoint_client(&peer, &name);
    let into = peer
        .open_port("in", sink(), PortType::MIDI_GENERIC | PortType::APPLICATION)
        .expect("a port");
    peer.connect_from(into, address)
        .expect("a subscription from the Endpoint");
    published.send(&[midi2_note_on()]).expect("a send");
    assert_eq!(next_ump(&peer), midi2_note_on());
    assert_eq!(published.scheduled(), 0);
}

/// The sending half of the Endpoint sends from another thread, and the receiving half reads on one:
/// the Endpoint stays on its thread.
#[test]
fn the_halves_cross_threads_while_the_endpoint_stays() {
    let _slot = crate::support::slot();
    let rig = Rig::open("publish");
    let name = unique("published");
    let published = rig
        .client
        .publish(main_thread(), &endpoint(&name, Protocol::Midi2))
        .expect("an Endpoint");
    let sender = published.sender();
    let receiver = published.receiver();

    let peer = Peer::open(&unique("peer"), MidiVersion::Midi2).expect("a peer");
    let (_, address) = endpoint_client(&peer, &name);
    let into = peer
        .open_port("in", sink(), PortType::MIDI_GENERIC | PortType::APPLICATION)
        .expect("a port");
    peer.connect_from(into, address)
        .expect("a subscription from the Endpoint");
    let out = peer
        .open_port(
            "out",
            source(),
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .expect("a port");
    peer.connect_to(out, address)
        .expect("a subscription to the Endpoint");
    std::thread::spawn(move || sender.send(&[midi2_note_on()]))
        .join()
        .expect("the sending thread ran")
        .expect("a send");
    assert_eq!(next_ump(&peer), midi2_note_on());
    peer.send_to_subscribers(out, &midi2_note_on())
        .expect("a send");
    let reader = std::thread::spawn(move || {
        // A bound that only guards a hang.
        let guard = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < guard {
            if let Some(arrival) = receiver.next_event() {
                return arrival;
            }
            std::thread::yield_now();
        }
        panic!("an arrival within the hang guard");
    });
    assert_eq!(
        reader.join().expect("the reading thread ran").ump,
        midi2_note_on()
    );
}

/// Dropping the Endpoint removes it from the system: its client exits.
#[test]
fn dropping_the_endpoint_removes_it() {
    let _slot = crate::support::slot();
    let rig = Rig::open("publish");
    let name = unique("published");
    let published = rig
        .client
        .publish(main_thread(), &endpoint(&name, Protocol::Midi1))
        .expect("an Endpoint");
    assert_eq!(published.protocol(), Protocol::Midi1);
    let peer = Peer::open(&unique("peer"), MidiVersion::Midi2).expect("a peer");
    endpoint_client(&peer, &name);
    let announcements = Announcements::open();
    drop(published);
    announcements.wait_until(|| clients_named(&peer, &name).is_empty());
}

/// Dropping the Endpoint removes it while a clone of its sender is alive, and the sender's next
/// send is refused as closed.
#[test]
fn dropping_the_endpoint_removes_it_while_a_sender_lives() {
    let _slot = crate::support::slot();
    let rig = Rig::open("publish");
    let name = unique("published");
    let published = rig
        .client
        .publish(main_thread(), &endpoint(&name, Protocol::Midi2))
        .expect("an Endpoint");
    let sender = published.sender();
    let peer = Peer::open(&unique("peer"), MidiVersion::Midi2).expect("a peer");
    endpoint_client(&peer, &name);
    let announcements = Announcements::open();
    drop(published);
    announcements.wait_until(|| clients_named(&peer, &name).is_empty());
    assert!(sender.is_closed());
    assert!(matches!(
        sender.send(&[midi2_note_on()]),
        Err(tutti_midi_os::Error::Closed)
    ));
}

/// Closing the Endpoint is the same removal, and the client's other handles go on.
#[test]
fn closing_the_endpoint_removes_it() {
    let _slot = crate::support::slot();
    let rig = Rig::open("publish");
    let name = unique("published");
    let published = rig
        .client
        .publish(main_thread(), &endpoint(&name, Protocol::Midi2))
        .expect("an Endpoint");
    let peer = Peer::open(&unique("peer"), MidiVersion::Midi2).expect("a peer");
    endpoint_client(&peer, &name);
    published
        .close()
        .expect("a close that waited for the release");
    // Closed means gone: no announcement is waited for.
    assert!(clients_named(&peer, &name).is_empty());
    assert!(!rig.client.is_closed());
}

/// The kernel keeps a client for as long as any process has a descriptor of it, so each one closes
/// as the application starts another program (`O_CLOEXEC`).
#[test]
fn no_descriptor_of_a_client_is_passed_on_to_a_child_process() {
    const O_CLOEXEC: u32 = 0o2_000_000;
    let _slot = crate::support::slot();
    let rig = Rig::open("publish");
    let _published = rig
        .client
        .publish(
            main_thread(),
            &endpoint(&unique("published"), Protocol::Midi2),
        )
        .expect("an Endpoint");
    let mut descriptors = 0;
    for entry in std::fs::read_dir("/proc/self/fd").expect("the descriptors") {
        let entry = entry.expect("a descriptor");
        // One of another test may close meanwhile.
        let Ok(file) = std::fs::read_link(entry.path()) else {
            continue;
        };
        if file != Path::new("/dev/snd/seq") {
            continue;
        }
        let info = Path::new("/proc/self/fdinfo").join(entry.file_name());
        let Ok(info) = std::fs::read_to_string(info) else {
            continue;
        };
        let mut lines = info.lines();
        let flags = lines.find_map(|line| line.strip_prefix("flags:"));
        let flags = u32::from_str_radix(flags.expect("flags").trim(), 8).expect("octal");
        assert_ne!(flags & O_CLOEXEC, 0, "{info}");
        descriptors += 1;
    }
    // Of the announcements and of the Endpoint: that of alsa-lib, and the one the thread waits on.
    assert!(descriptors >= 4, "{descriptors}");
}
