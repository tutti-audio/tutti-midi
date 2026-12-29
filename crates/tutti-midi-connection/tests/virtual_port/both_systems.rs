//! The cases that run over the test's MIDI system and over that of the computer.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TrySendError;
use std::thread;
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_connection::tutti_midi_os::{Error, OsPortIdentity, PortDirection, SavedPort};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{ConnectionState, InputConfig, InputEvent};

use crate::other_program::OtherProgram;
use crate::support::{
    InputWithEvents, OutputWithEvents, endpoint_speaking, main_thread, note_off, note_on, publish,
    wait_until, wait_until_thrown_away,
};

pub(crate) type Case = fn(&mut dyn OtherProgram);

macro_rules! cases {
    ($($name:ident),* $(,)?) => {
        pub(crate) const ALL: &[(&str, Case)] = &[$((stringify!($name), $name)),*];
    };
}

cases![
    a_published_port_receives_and_sends,
    a_drop_ends_the_notes_and_removes_the_port,
    a_close_ends_a_scheduled_note_after_it_starts,
    a_closed_port_published_again_is_connected_again,
    dropping_a_connection_ends_the_notes_it_sent,
    dropping_the_ports_and_the_connections_leaves_the_port,
    all_ports_leaves_the_published_ones_out,
    a_saved_config_waits_until_the_port_is_published,
    passing_on_what_arrives_at_a_port_to_itself_does_not_loop,
    two_ports_connected_both_ways_do_not_loop,
    what_a_midi_1_port_does_not_take_is_not_sent_through_it,
    a_name_is_refused_while_a_port_has_it,
    a_clock_goes_both_ways,
    arrivals_with_no_input_connected_are_thrown_away,
    a_close_while_another_thread_sends_leaves_no_note_on,
];

fn a_published_port_receives_and_sends(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    assert_eq!(port.protocol(), Protocol::Midi1);
    assert!(matches!(port.state(), ConnectionState::Running));
    assert!(port.error().is_none());
    assert!(!ports.list().iter().any(|listed| listed.name == name));

    let input = InputWithEvents::open(&ports, &port);
    let output = OutputWithEvents::open(&ports, &port);
    let opened = output.connection.open_port().expect("open");
    assert_eq!(opened.name, name);
    assert_eq!(opened.identity, OsPortIdentity::Published(name.clone()));
    assert_eq!(opened.direction, PortDirection::Bidirectional);
    other.connect(&name);

    let before = Instant::now();
    other.send(&name, &[note_on(60), note_off(60)]);
    let InputEvent::Received { at, packet, .. } = input.next_event() else {
        panic!("nothing arrived");
    };
    assert_eq!(packet, note_on(60));
    assert!(before <= at && at <= Instant::now());
    assert_eq!(input.next_packet(), note_off(60));

    output.send_now(&[note_on(62), note_off(62)]);
    assert_eq!(other.next_packet(&name), note_on(62));
    assert_eq!(other.next_packet(&name), note_off(62));
    assert_eq!(port.losses().lost, 0);
    assert_eq!(input.connection.losses().lost, 0);
    assert_eq!(output.connection.losses().lost, 0);
}

fn a_drop_ends_the_notes_and_removes_the_port(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    let input = InputWithEvents::open(&ports, &port);
    let output = OutputWithEvents::open(&ports, &port);
    other.connect(&name);
    output.send_now(&[note_on(60)]);
    assert_eq!(other.next_packet(&name), note_on(60));

    drop(port);
    // By the time the drop returns, the connections have left the port and ask for it.
    assert!(output.is_waiting());
    assert!(matches!(
        input.connection.state(),
        ConnectionState::Lost(None)
    ));
    let refused = output.connection.send_at(Instant::now(), &[note_on(61)]);
    assert!(matches!(refused, Err(TrySendError::Disconnected(_))));
    assert_eq!(other.next_packet(&name), note_off(60));
    other.wait_until_gone(&name);
    assert!(input.expect_closed().is_none());
    assert!(output.expect_closed().is_none());
    assert_eq!(other.packets_so_far(&name), []);
}

fn a_close_ends_a_scheduled_note_after_it_starts(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    let output = OutputWithEvents::open(&ports, &port);
    other.connect(&name);
    let at = Instant::now() + Duration::from_millis(100);
    output
        .connection
        .send_at(at, &[note_on(60)])
        .expect("there is room");
    port.close().expect("it closes");
    // The close waited for what was scheduled.
    assert!(Instant::now() >= at);
    assert_eq!(other.next_packet(&name), note_on(60));
    assert_eq!(other.next_packet(&name), note_off(60));
}

fn a_closed_port_published_again_is_connected_again(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    let saved = SavedPort::from(&port);
    let input = InputWithEvents::open(&ports, saved.clone());
    let output = OutputWithEvents::open(&ports, saved);
    port.close().expect("it closes");
    assert!(input.expect_closed().is_none());
    assert!(output.expect_closed().is_none());

    let _port = publish(&ports, &name);
    input.expect_opened();
    output.expect_opened();
    other.connect(&name);
    other.send(&name, &[note_on(60)]);
    assert_eq!(input.next_packet(), note_on(60));
    output.send_now(&[note_on(62)]);
    assert_eq!(other.next_packet(&name), note_on(62));
}

fn dropping_a_connection_ends_the_notes_it_sent(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    let kept = OutputWithEvents::open(&ports, &port);
    let dropped = OutputWithEvents::open(&ports, &port);
    other.connect(&name);
    kept.send_now(&[note_on(60)]);
    dropped.send_now(&[note_on(62)]);
    assert_eq!(other.next_packet(&name), note_on(60));
    assert_eq!(other.next_packet(&name), note_on(62));
    drop(dropped);
    assert_eq!(other.next_packet(&name), note_off(62));
    drop(kept);
    assert_eq!(other.next_packet(&name), note_off(60));
}

fn dropping_the_ports_and_the_connections_leaves_the_port(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    let input = InputWithEvents::open(&ports, &port);
    let output = OutputWithEvents::open(&ports, &port);
    other.connect(&name);
    output.send_now(&[note_on(60)]);
    assert_eq!(other.next_packet(&name), note_on(60));
    drop((input, output, ports));
    assert_eq!(other.next_packet(&name), note_off(60));
    assert!(matches!(port.state(), ConnectionState::Running));
    // Nothing is connected to it, and others still send.
    other.send(&name, &[note_on(61)]);
    port.close().expect("it closes");
    other.wait_until_gone(&name);
}

fn all_ports_leaves_the_published_ones_out(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    let all = InputWithEvents::connect(&ports, InputConfig::default());
    let named = InputWithEvents::open(&ports, &port);
    other.connect(&name);
    other.send(&name, &[note_on(60)]);
    assert_eq!(named.next_packet(), note_on(60));
    let is_published = |identity: &OsPortIdentity| matches!(identity, OsPortIdentity::Published(_));
    let open = all.connection.open_ports();
    assert!(
        !open.iter().any(|port| is_published(&port.identity)),
        "{open:?}"
    );
    // By now the thread has looked at the ports for both.
    for event in all.events.try_iter() {
        if let InputEvent::Opened(port) = event {
            assert!(!is_published(&port.identity), "{port:?}");
        }
    }
}

fn a_saved_config_waits_until_the_port_is_published(other: &mut dyn OtherProgram) {
    let name = other.make_unique("Synth");
    // What one run of the program saves.
    let saved = {
        let ports = other.ports();
        let port = publish(&ports, &name);
        SavedPort::from(&port)
    };
    assert_eq!(
        saved,
        SavedPort::new(OsPortIdentity::Published(name.clone()), name.clone())
    );

    // And another loads, before it has published the port.
    let ports = other.ports();
    let input = InputWithEvents::connect(&ports, InputConfig::port(saved.clone()));
    let output =
        OutputWithEvents::connect(&ports, tutti_midi_connection::OutputConfig::port(saved));
    assert!(matches!(input.next_event(), InputEvent::Missing));
    wait_until("the output waits", || output.is_waiting());

    let _port = publish(&ports, &name);
    input.expect_opened();
    output.expect_opened();
    other.connect(&name);
    other.send(&name, &[note_on(60)]);
    assert_eq!(input.next_packet(), note_on(60));
    output.send_now(&[note_on(62)]);
    assert_eq!(other.next_packet(&name), note_on(62));
}

/// An input of the port `from` whose function sends to an output of the port `to`: what a
/// program does that passes on what it gets. Returns the two connections and what is passed on.
fn pass_on(
    ports: &tutti_midi_connection::Ports,
    from: &tutti_midi_connection::VirtualPort,
    to: &tutti_midi_connection::VirtualPort,
) -> (
    tutti_midi_connection::InputConnection,
    std::sync::mpsc::Receiver<Ump>,
) {
    let output = OutputWithEvents::open(ports, to);
    let (passed, packets) = std::sync::mpsc::channel();
    let (opened, openings) = std::sync::mpsc::channel();
    let input = ports.connect_input(InputConfig::port(from), move |event| match event {
        InputEvent::Opened(_) => {
            let _ = opened.send(());
        }
        InputEvent::Received { packet, at, .. } => {
            let _ = output.connection.send_at(at, &[packet]);
            let _ = passed.send(packet);
        }
        _ => {}
    });
    openings
        .recv_timeout(crate::support::HANG_GUARD)
        .expect("it opens");
    (input, packets)
}

fn passing_on_what_arrives_at_a_port_to_itself_does_not_loop(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    let (_input, passed) = pass_on(&ports, &port, &port);
    other.connect(&name);
    other.send(&name, &[note_on(60)]);
    assert_eq!(other.next_packet(&name), note_on(60));
    other.send(&name, &[note_off(60)]);
    assert_eq!(other.next_packet(&name), note_off(60));
    // Nothing that the port sent came back to it.
    other.wait_for_delivery();
    let passed: Vec<Ump> = passed.try_iter().collect();
    assert_eq!(passed, [note_on(60), note_off(60)]);
}

fn two_ports_connected_both_ways_do_not_loop(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let (first_name, second_name) = (other.make_unique("First"), other.make_unique("Second"));
    let first = publish(&ports, &first_name);
    let second = publish(&ports, &second_name);
    let (_there, passed_there) = pass_on(&ports, &first, &second);
    let (_back, passed_back) = pass_on(&ports, &second, &first);
    other.connect(&first_name);
    other.connect(&second_name);
    other.send(&first_name, &[note_on(60)]);
    assert_eq!(other.next_packet(&second_name), note_on(60));
    other.send(&second_name, &[note_on(62)]);
    assert_eq!(other.next_packet(&first_name), note_on(62));
    other.wait_for_delivery();
    assert_eq!(passed_there.try_iter().collect::<Vec<_>>(), [note_on(60)]);
    assert_eq!(passed_back.try_iter().collect::<Vec<_>>(), [note_on(62)]);
}

fn what_a_midi_1_port_does_not_take_is_not_sent_through_it(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    let output = OutputWithEvents::open(&ports, &port);
    other.connect(&name);
    // A MIDI 2.0 Channel Voice message of a reserved status, which is not translated.
    let reserved = Ump::masked([0x4070_0000, 0, 0, 0]);
    output.send_now(&[reserved, note_on(62)]);
    assert_eq!(other.next_packet(&name), note_on(62));
    assert_eq!(output.connection.losses().refused, 1);
    // What was left out has no end.
    output.connection.release();
    assert_eq!(other.next_packet(&name), note_off(62));
    assert_eq!(other.packets_so_far(&name), []);
    // A connection made later does not count what was refused before it.
    drop(output);
    let later = OutputWithEvents::open(&ports, &port);
    later.send_now(&[note_on(64)]);
    assert_eq!(other.next_packet(&name), note_on(64));
    assert_eq!(later.connection.losses().refused, 0);
}

fn a_name_is_refused_while_a_port_has_it(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    let again = ports.publish(main_thread(), &endpoint_speaking(&name, Protocol::Midi2));
    assert!(
        matches!(&again, Err(Error::NameInUse(taken)) if *taken == name),
        "{again:?}"
    );
    // Another name is free, and this one is too once its port is gone.
    let _second = publish(&ports, &other.make_unique("Bass"));
    drop(port);
    let _again = publish(&ports, &name);
}

/// A Timing Clock, and a Start.
const CLOCK: u32 = 0x10F8_0000;
const START: u32 = 0x10FA_0000;

fn a_clock_goes_both_ways(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    let input = InputWithEvents::open(&ports, &port);
    let output = OutputWithEvents::open(&ports, &port);
    other.connect(&name);
    let clock = Ump::masked([CLOCK, 0, 0, 0]);
    let start = Ump::masked([START, 0, 0, 0]);
    // Following: each pulse comes with the time it arrived.
    let mut last = Instant::now();
    for _ in 0..24 {
        other.send(&name, &[clock]);
        let InputEvent::Received { at, packet, .. } = input.next_event() else {
            panic!("no pulse");
        };
        assert_eq!(packet, clock);
        assert!(at >= last);
        last = at;
    }
    // Leading: each pulse is scheduled, 120 quarter notes a minute. The start has the time of the
    // first one: what is sent for one time goes in the order of the calls.
    let first = Instant::now();
    let is_sent = output.connection.send_at(first, &[start]);
    is_sent.expect("there is room");
    for pulse in 0..24 {
        let at = first + Duration::from_micros(20_833) * pulse;
        output
            .connection
            .send_at(at, &[clock])
            .expect("there is room");
    }
    assert_eq!(other.next_packet(&name), start);
    for _ in 0..24 {
        assert_eq!(other.next_packet(&name), clock);
    }
}

fn arrivals_with_no_input_connected_are_thrown_away(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    let port = publish(&ports, &name);
    other.connect(&name);
    // More than the queue has room for: none is left to be counted as lost. Each note ends, as an
    // output keeps a record of those that sound, with room for fewer.
    for _ in 0..50 {
        for _ in 0..50 {
            other.send(&name, &[note_on(60), note_off(60)]);
        }
        other.let_it_read();
    }
    other.wait_for_delivery();
    wait_until_thrown_away(&ports, &port);
    let input = InputWithEvents::open(&ports, &port);
    other.send(&name, &[note_on(62)]);
    assert_eq!(input.next_packet(), note_on(62));
    assert_eq!(input.connection.losses().lost, 0);
    assert_eq!(port.losses().lost, 0);
}

fn a_close_while_another_thread_sends_leaves_no_note_on(other: &mut dyn OtherProgram) {
    let ports = other.ports();
    let name = other.make_unique("Synth");
    for _ in 0..20 {
        let port = publish(&ports, &name);
        let output = OutputWithEvents::open(&ports, &port);
        let connection = Arc::new(output.connection);
        other.connect(&name);
        let has_sent = Arc::new(AtomicBool::new(false));
        let sender = thread::spawn({
            let (connection, has_sent) = (Arc::clone(&connection), Arc::clone(&has_sent));
            move || {
                for key in (0..128).cycle() {
                    for packet in [note_on(key), note_off(key)] {
                        match connection.send_at(Instant::now(), &[packet]) {
                            Ok(()) => has_sent.store(true, Ordering::Release),
                            Err(TrySendError::Disconnected(_)) => return,
                            Err(TrySendError::Full(_)) => thread::yield_now(),
                        }
                    }
                }
            }
        });
        wait_until("it sends", || has_sent.load(Ordering::Acquire));
        port.close().expect("it closes");
        sender.join().expect("the sender ends");
        other.wait_until_gone(&name);
        let mut on = [0_u32; 128];
        for packet in other.packets_so_far(&name) {
            let [word, ..]: [u32; 4] = packet.into();
            let key = (word >> 8 & 0x7F) as usize;
            match word >> 20 & 0xF {
                0x9 => on[key] += 1,
                _ => on[key] = on[key].saturating_sub(1),
            }
        }
        assert_eq!(on, [0; 128], "notes are left on");
    }
}
