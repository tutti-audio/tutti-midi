//! The cases.

use std::time::Duration;
use tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
use tutti_midi_os::tutti_ump::Group;
use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::discovery::{Capabilities, Endpoint, Protocols};
use tutti_midi_os::tutti_ump::function_block::{Block, Direction, GroupRange, GroupsSpanned};
use tutti_midi_os::tutti_ump::midi1::device_inquiry::IdentityReply;
use tutti_midi_os::tutti_ump::stream::{EndpointName, Protocol};
use tutti_midi_os::{Backend, Builder, Error, Event, OsPortIdentity, PortDirection};

use crate::support::{HANG_GUARD, Peer, Rig, unique};

/// Every case, by name.
pub(crate) const ALL: &[(&str, fn())] = &[
    (
        "a_peers_endpoints_are_listed_as_ports_in_the_protocol_the_system_reports",
        a_peers_endpoints_are_listed_as_ports_in_the_protocol_the_system_reports,
    ),
    (
        "a_second_open_is_busy_and_a_reopened_client_lists_what_appeared_after_the_close",
        a_second_open_is_busy_and_a_reopened_client_lists_what_appeared_after_the_close,
    ),
    (
        "a_peers_packets_arrive_in_order_with_times_that_do_not_run_backward",
        a_peers_packets_arrive_in_order_with_times_that_do_not_run_backward,
    ),
    (
        "what_an_output_sends_reaches_a_peers_destination_in_order",
        what_an_output_sends_reaches_a_peers_destination_in_order,
    ),
    (
        "send_at_is_delivered_in_the_order_of_the_times_and_close_waits_for_them",
        send_at_is_delivered_in_the_order_of_the_times_and_close_waits_for_them,
    ),
    (
        "a_send_at_of_more_than_one_list_is_refused_whole",
        a_send_at_of_more_than_one_list_is_refused_whole,
    ),
    (
        "a_close_that_times_out_counts_what_it_gave_up_on",
        a_close_that_times_out_counts_what_it_gave_up_on,
    ),
    (
        "a_midi1_port_refuses_type_4_and_passes_type_2",
        a_midi1_port_refuses_type_4_and_passes_type_2,
    ),
    (
        "a_peer_that_goes_ends_the_handles_open_on_its_ports",
        a_peer_that_goes_ends_the_handles_open_on_its_ports,
    ),
    (
        "an_input_closes_and_opens_again",
        an_input_closes_and_opens_again,
    ),
    (
        "the_capabilities_follow_what_the_system_reports",
        the_capabilities_follow_what_the_system_reports,
    ),
    (
        "a_published_endpoint_is_found_by_another_process_and_never_listed_to_its_client",
        a_published_endpoint_is_found_by_another_process_and_never_listed_to_its_client,
    ),
    (
        "an_endpoint_is_published_right_after_the_open",
        an_endpoint_is_published_right_after_the_open,
    ),
    (
        "a_reopened_client_does_not_list_an_endpoint_that_is_still_up",
        a_reopened_client_does_not_list_an_endpoint_that_is_still_up,
    ),
    (
        "what_the_sender_sends_from_another_thread_reaches_a_peer_in_order",
        what_the_sender_sends_from_another_thread_reaches_a_peer_in_order,
    ),
    (
        "what_a_peer_writes_arrives_at_the_receiver_on_another_thread",
        what_a_peer_writes_arrives_at_the_receiver_on_another_thread,
    ),
    (
        "closing_the_endpoint_removes_it_and_a_sender_that_outlives_it_is_refused",
        closing_the_endpoint_removes_it_and_a_sender_that_outlives_it_is_refused,
    ),
    (
        "closing_with_packets_still_scheduled_delivers_those_scheduled_behind_them",
        closing_with_packets_still_scheduled_delivers_those_scheduled_behind_them,
    ),
    (
        "what_separate_calls_schedule_for_one_time_arrives_in_their_order",
        what_separate_calls_schedule_for_one_time_arrives_in_their_order,
    ),
];

/// The packet of a MIDI 2.0 Note On, channel 1, key `key`.
fn note(key: u32) -> Ump {
    Ump::masked([0x4090_0000 | (key << 8), 0x8000_0000, 0, 0])
}

/// The words of `ump` as the peer prints them.
fn words(ump: &Ump) -> String {
    ump.words()
        .iter()
        .map(|word| format!("{word:08x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A source is an input port and a destination an output port, each under its `MIDIUniqueID`, in
/// the protocol the system reports for it.
fn a_peers_endpoints_are_listed_as_ports_in_the_protocol_the_system_reports() {
    let rig = Rig::open("list");
    rig.ready();
    let name = unique("list");
    let _source = Peer::source(&format!("{name}-src"), Protocol::Midi2);
    let _destination = Peer::destination(&format!("{name}-dst"), Protocol::Midi1);
    let source = rig.listed(&format!("{name}-src"));
    let destination = rig.listed(&format!("{name}-dst"));
    assert_eq!(source.direction, PortDirection::Input);
    assert_eq!(destination.direction, PortDirection::Output);
    assert_eq!(source.protocol, Some(Protocol::Midi2));
    assert_eq!(destination.protocol, Some(Protocol::Midi1));
    for port in [&source, &destination] {
        let OsPortIdentity::CoreMidi(unique_id) = port.identity else {
            panic!("a Core MIDI identity: {:?}", port.identity);
        };
        assert_eq!(u64::from(port.id), u64::from(unique_id.cast_unsigned()));
    }
}

/// The process has one client: a second `open` while one is open is `ResourceBusy`, and a client
/// that is closed frees it for the next, which lists a port that appeared after the first closed:
/// the process's thread keeps running the client's loop, so Core MIDI's list goes on updating.
fn a_second_open_is_busy_and_a_reopened_client_lists_what_appeared_after_the_close() {
    let rig = Rig::open("busy");
    rig.ready();
    assert!(matches!(
        Builder::new().backend(Backend::CoreMidi).open(),
        Err(Error::ResourceBusy)
    ));
    rig.client.close();
    assert!(rig.client.error().is_none(), "a close is no failure");
    let name = unique("busy");
    let _source = Peer::source(&format!("{name}-src"), Protocol::Midi2);
    let again = Rig::open("busy-again");
    again.ready();
    again.listed(&format!("{name}-src"));
    // A port that appears while the second client is open is listed too.
    let _later = Peer::source(&format!("{name}-later"), Protocol::Midi2);
    again.listed(&format!("{name}-later"));
}

/// What a peer's source sends arrives in order, with times that never run backward and are never
/// after the read.
fn a_peers_packets_arrive_in_order_with_times_that_do_not_run_backward() {
    let rig = Rig::open("receive");
    rig.ready();
    let name = unique("receive");
    let mut peer = Peer::source(&name, Protocol::Midi2);
    let port = rig.listed(&name);
    let input = rig.client.open_input(&port).expect("an input");
    assert_eq!(input.protocol(), Some(Protocol::Midi2));
    assert_eq!(input.port(), port.id);
    for key in 40..45 {
        peer.send(&words(&note(key)));
    }
    let mut arrivals = Vec::new();
    while arrivals.len() < 5 {
        match input.next_event() {
            Some(arrival) => arrivals.push(arrival),
            None => rig.wait(),
        }
    }
    let read = rig.client.now();
    let keys: Vec<u32> = arrivals
        .iter()
        .map(|arrival| (arrival.ump.words()[0] >> 8) & 0x7F)
        .collect();
    assert_eq!(keys, (40..45).collect::<Vec<_>>());
    assert!(
        arrivals
            .windows(2)
            .all(|pair| pair[0].arrived_at <= pair[1].arrived_at)
    );
    assert!(arrivals.iter().all(|arrival| arrival.arrived_at <= read));
    assert_eq!(input.losses().lost, 0);
}

/// What an output sends now reaches the destination in order.
fn what_an_output_sends_reaches_a_peers_destination_in_order() {
    let rig = Rig::open("send");
    rig.ready();
    let name = unique("send");
    let peer = Peer::destination(&name, Protocol::Midi2);
    let port = rig.listed(&name);
    let output = rig.client.open_output(&port).expect("an output");
    assert_eq!(output.protocol(), Some(Protocol::Midi2));
    output.send(&[note(60), note(61)]).expect("a send");
    output.send(&[note(62)]).expect("a send");
    for key in 60..63 {
        assert_eq!(peer.next_line(), format!("got {}", words(&note(key))));
    }
}

/// A `send_at` of more than one event list is refused whole, with nothing sent: the next send
/// arrives first.
fn a_send_at_of_more_than_one_list_is_refused_whole() {
    let rig = Rig::open("send-at-full");
    rig.ready();
    let name = unique("send-at-full");
    let peer = Peer::destination(&name, Protocol::Midi2);
    let port = rig.listed(&name);
    let output = rig.client.open_output(&port).expect("an output");
    // 5 000 packets of two words and a header each are more than the 16 000 words of a list.
    let batch: Vec<Ump> = (0..5_000).map(|n| note(n % 128)).collect();
    let refused = output.send_at(rig.client.now(), &batch);
    assert!(
        matches!(&refused, Err(std::sync::mpsc::TrySendError::Full(returned)) if returned.len() == batch.len()),
        "the whole call comes back: {refused:?}"
    );
    output.send(&[note(1)]).expect("a send");
    assert_eq!(peer.next_line(), format!("got {}", words(&note(1))));
}

/// A close that cannot wait for packets scheduled far ahead gives up at the close timeout,
/// unschedules them and says how many in `unsent`.
fn a_close_that_times_out_counts_what_it_gave_up_on() {
    let rig = Rig::with("close-times-out", |builder| {
        builder.close_timeout(Duration::from_millis(50))
    });
    rig.ready();
    let name = unique("close-times-out");
    let _peer = Peer::destination(&name, Protocol::Midi2);
    let port = rig.listed(&name);
    let output = rig.client.open_output(&port).expect("an output");
    output
        .send_at(
            rig.client.now() + Duration::from_secs(3_600),
            &[note(1), note(2), note(3)],
        )
        .expect("scheduled");
    match output.close() {
        Err(Error::TimedOut { unsent, .. }) => assert_eq!(unsent.lost, 3),
        other => panic!("a timed out close with the count: {other:?}"),
    }
}

/// On a port in MIDI 1.0 a packet of Type 0x4 is refused by name and a MIDI 1.0 packet goes
/// through; an input on a MIDI 1.0 source delivers a MIDI 1.0 packet as it came.
fn a_midi1_port_refuses_type_4_and_passes_type_2() {
    let rig = Rig::open("midi1");
    rig.ready();
    let name = unique("midi1");
    let peer = Peer::destination(&format!("{name}-dst"), Protocol::Midi1);
    let mut source = Peer::source(&format!("{name}-src"), Protocol::Midi1);
    let (destination, from) = (
        rig.listed(&format!("{name}-dst")),
        rig.listed(&format!("{name}-src")),
    );
    assert_eq!(destination.protocol, Some(Protocol::Midi1));
    let output = rig.client.open_output(&destination).expect("an output");
    assert!(matches!(
        output.send(&[note(60)]),
        Err(Error::NotInProtocol {
            index: 0,
            protocol: Protocol::Midi1
        })
    ));
    let one_word = Ump::masked([0x2090_3C40, 0, 0, 0]);
    output.send(&[one_word]).expect("a send");
    assert_eq!(peer.next_line(), format!("got {}", words(&one_word)));
    let input = rig.client.open_input(&from).expect("an input");
    source.send(&words(&one_word));
    let arrival = loop {
        match input.next_event() {
            Some(arrival) => break arrival,
            None => rig.wait(),
        }
    };
    assert_eq!(arrival.ump, one_word);
    assert_eq!(input.losses().lost, 0);
}

/// `send_at` hands Core MIDI the time on its own clock: what is sent for a later time arrives after
/// what is sent for an earlier one, whatever order the calls came in, and `close` returns when the
/// time of the last has come.
fn send_at_is_delivered_in_the_order_of_the_times_and_close_waits_for_them() {
    let rig = Rig::open("send-at");
    rig.ready();
    let name = unique("send-at");
    let peer = Peer::destination(&name, Protocol::Midi2);
    let port = rig.listed(&name);
    let output = rig.client.open_output(&port).expect("an output");
    let now = rig.client.now();
    output
        .send_at(now + Duration::from_millis(80), &[note(2)])
        .expect("scheduled");
    output
        .send_at(now + Duration::from_millis(40), &[note(1)])
        .expect("scheduled");
    assert_eq!(output.scheduled(), 0, "Core MIDI holds the packets");
    output.close().expect("a close that waited for the times");
    assert_eq!(peer.next_line(), format!("got {}", words(&note(1))));
    assert_eq!(peer.next_line(), format!("got {}", words(&note(2))));
}

/// A peer that goes takes its endpoints out of the list, which ends the inputs and outputs open on
/// them with `NotFound`.
fn a_peer_that_goes_ends_the_handles_open_on_its_ports() {
    let rig = Rig::open("gone");
    rig.ready();
    let name = unique("gone");
    let source = Peer::source(&format!("{name}-src"), Protocol::Midi2);
    let destination = Peer::destination(&format!("{name}-dst"), Protocol::Midi2);
    let (source_port, destination_port) = (
        rig.listed(&format!("{name}-src")),
        rig.listed(&format!("{name}-dst")),
    );
    let input = rig.client.open_input(&source_port).expect("an input");
    let output = rig
        .client
        .open_output(&destination_port)
        .expect("an output");
    drop((source, destination));
    // Both can be gone in one listing, so one read takes both.
    let mut gone = Vec::new();
    rig.wait_for_event(|event| {
        if let Event::Gone(id) = event {
            gone.push(id);
        }
        (gone.contains(&source_port.id) && gone.contains(&destination_port.id)).then_some(())
    });
    assert!(input.is_closed() && output.is_closed());
    assert!(matches!(input.error(), Some(Error::NotFound(id)) if id == source_port.id));
    assert!(matches!(output.error(), Some(Error::NotFound(id)) if id == destination_port.id));
}

/// An input that is closed lets go of its source, which opens again.
fn an_input_closes_and_opens_again() {
    let rig = Rig::open("reopen");
    rig.ready();
    let name = unique("reopen");
    let _peer = Peer::source(&name, Protocol::Midi2);
    let port = rig.listed(&name);
    rig.client
        .open_input(&port)
        .expect("an input")
        .close()
        .expect("a close");
    rig.client.open_input(&port).expect("an input again");
}

/// Core MIDI speaks MIDI 2.0 and System Exclusive as UMP, reports UMP Endpoints and publishes one.
fn the_capabilities_follow_what_the_system_reports() {
    let rig = Rig::open("capabilities");
    rig.ready();
    let capabilities = rig.client.capabilities();
    assert!(capabilities.has_midi2() && capabilities.has_sysex());
    assert!(capabilities.has_endpoint_info() && capabilities.has_virtual_endpoint());
    assert_eq!(rig.client.backend(), Some(Backend::CoreMidi));
}

/// An Endpoint of one block over Groups 1 and 2, named `name`.
fn endpoint(name: &str) -> Endpoint {
    let groups = GroupRange::new(Group::MIN, GroupsSpanned::new(2).unwrap()).unwrap();
    Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi2)
        .identity(IdentityReply::MIDI2_NON_COMMERCIAL)
        .name(EndpointName::new(name).unwrap())
        .block(Block::new(Direction::Bidirectional, groups))
        .static_function_blocks()
        .build()
        .unwrap()
}

/// What a published Endpoint is, to another process and to its own client: another process finds
/// its source under the port id the endpoint reports, and its client never lists it.
fn a_published_endpoint_is_found_by_another_process_and_never_listed_to_its_client() {
    let rig = Rig::open("publish");
    rig.ready();
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let name = unique("published");
    let published = rig
        .client
        .publish(main, &endpoint(&name))
        .expect("an Endpoint");
    let (_reader, id) = Peer::reader(&name);
    assert_eq!(u64::from(published.port()), u64::from(id.cast_unsigned()));
    assert_eq!(published.protocol(), Protocol::Midi2);
    // A marker port that appears after the publish is listed, so a listing has followed it.
    let marker = unique("marker");
    let _marker = Peer::source(&marker, Protocol::Midi2);
    rig.listed(&marker);
    assert!(
        rig.client
            .ports()
            .iter()
            .all(|port| !port.name.contains(&name))
    );
}

/// `open` returns before the process's Core MIDI client is made, and a publish waits for it.
fn an_endpoint_is_published_right_after_the_open() {
    let rig = Rig::open("publish-at-once");
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let name = unique("at-once");
    let published = rig
        .client
        .publish(main, &endpoint(&name))
        .expect("an Endpoint");
    let (_reader, id) = Peer::reader(&name);
    assert_eq!(u64::from(published.port()), u64::from(id.cast_unsigned()));
}

/// An Endpoint that outlives its client is still the process's own: a client opened after the first
/// closed does not list it.
fn a_reopened_client_does_not_list_an_endpoint_that_is_still_up() {
    let rig = Rig::open("reopen-own");
    rig.ready();
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let name = unique("reopen-own");
    let published = rig
        .client
        .publish(main, &endpoint(&name))
        .expect("an Endpoint");
    rig.client.close();
    let again = Rig::open("reopen-own-again");
    again.ready();
    let marker = unique("marker");
    let _marker = Peer::source(&marker, Protocol::Midi2);
    again.listed(&marker);
    assert!(
        again
            .client
            .ports()
            .iter()
            .all(|port| !port.name.contains(&name))
    );
    drop(published);
}

/// The sending half sends from another thread, and what it sends reaches another process in order.
fn what_the_sender_sends_from_another_thread_reaches_a_peer_in_order() {
    let rig = Rig::open("sender");
    rig.ready();
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let name = unique("sender");
    let published = rig
        .client
        .publish(main, &endpoint(&name))
        .expect("an Endpoint");
    let (reader, _) = Peer::reader(&name);
    let sender = published.sender();
    std::thread::spawn(move || {
        sender.send(&[note(60), note(61)]).expect("a send");
        sender.send(&[note(62)]).expect("a send");
    })
    .join()
    .expect("the sending thread ran");
    for key in 60..63 {
        assert_eq!(reader.next_line(), format!("got {}", words(&note(key))));
    }
}

/// What another process writes arrives at the receiving half on another thread, in order, with
/// times that do not run backward.
fn what_a_peer_writes_arrives_at_the_receiver_on_another_thread() {
    let rig = Rig::open("receiver");
    rig.ready();
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let name = unique("receiver");
    let published = rig
        .client
        .publish(main, &endpoint(&name))
        .expect("an Endpoint");
    let (mut writer, _) = Peer::writer(&name);
    let receiver = published.receiver();
    for key in 40..45 {
        writer.send(&words(&note(key)));
    }
    let arrivals = std::thread::spawn(move || {
        let mut arrivals = Vec::new();
        // A bound that only guards a hang.
        let guard = std::time::Instant::now() + HANG_GUARD;
        while arrivals.len() < 5 && std::time::Instant::now() < guard {
            match receiver.next_event() {
                Some(arrival) => arrivals.push(arrival),
                None => std::thread::yield_now(),
            }
        }
        arrivals
    })
    .join()
    .expect("the reading thread ran");
    let keys: Vec<u32> = arrivals
        .iter()
        .map(|arrival| (arrival.ump.words()[0] >> 8) & 0x7F)
        .collect();
    assert_eq!(keys, (40..45).collect::<Vec<_>>());
    assert!(
        arrivals
            .windows(2)
            .all(|pair| pair[0].arrived_at <= pair[1].arrived_at)
    );
    assert!(
        arrivals
            .iter()
            .all(|arrival| arrival.arrived_at <= rig.client.now())
    );
}

/// Closing the Endpoint removes it from Core MIDI's list before `close` returns, and a send of a
/// sender that outlives it is refused as closed.
fn closing_the_endpoint_removes_it_and_a_sender_that_outlives_it_is_refused() {
    let rig = Rig::open("close");
    rig.ready();
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let name = unique("close");
    let published = rig
        .client
        .publish(main, &endpoint(&name))
        .expect("an Endpoint");
    let sender = published.sender();
    // Core MIDI keeps a record of the Endpoint after it is gone, without its source: the source is
    // what other applications see.
    let source_id = u64::from(published.port());
    let listed = || {
        tutti_core_midi::sources()
            .iter()
            .any(|source| u64::from(source.id().get().cast_unsigned()) == source_id)
    };
    assert!(listed());
    published
        .close()
        .expect("a close that waited for the removal");
    assert!(!listed());
    assert!(matches!(sender.send(&[note(60)]), Err(Error::Closed)));
}

/// What is scheduled behind a packet that is still scheduled, as the end of a note is behind its
/// start, is delivered by the close that follows at once.
fn closing_with_packets_still_scheduled_delivers_those_scheduled_behind_them() {
    let rig = Rig::open("close-scheduled");
    rig.ready();
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let name = unique("close-scheduled");
    let published = rig
        .client
        .publish(main, &endpoint(&name))
        .expect("an Endpoint");
    let (reader, _) = Peer::reader(&name);
    let note_off = Ump::masked([0x4080_3C00, 0x8000_0000, 0, 0]);
    let at = rig.client.now() + Duration::from_millis(500);
    published
        .send_at(at, &[note(60)])
        .expect("the start is taken");
    published
        .send_at(at, &[note_off])
        .expect("the end is taken");
    published.close().expect("a close that waited for both");
    assert_eq!(reader.next_line(), format!("got {}", words(&note(60))));
    assert_eq!(reader.next_line(), format!("got {}", words(&note_off)));
}

/// Six packets for one time, each in a call of its own, over an output and over a published
/// Endpoint. Twenty rounds, as one that is not ordered may come out right by chance.
fn what_separate_calls_schedule_for_one_time_arrives_in_their_order() {
    let rig = Rig::open("one-time");
    rig.ready();
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let (device, name) = (unique("one-time-device"), unique("one-time"));
    let peer = Peer::destination(&device, Protocol::Midi2);
    let output = rig
        .client
        .open_output(&rig.listed(&device))
        .expect("an output");
    let published = rig
        .client
        .publish(main, &endpoint(&name))
        .expect("an Endpoint");
    let (reader, _) = Peer::reader(&name);
    let keys = 60..66;
    let expected: Vec<_> = keys
        .clone()
        .map(|key| format!("got {}", words(&note(key))))
        .collect();
    for _ in 0..20 {
        let at = rig.client.now() + Duration::from_millis(50);
        for key in keys.clone() {
            output.send_at(at, &[note(key)]).expect("scheduled");
            published.send_at(at, &[note(key)]).expect("scheduled");
        }
        for receiver in [&peer, &reader] {
            let got: Vec<_> = keys.clone().map(|_| receiver.next_line()).collect();
            assert_eq!(got, expected);
        }
    }
}
