use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_connection::tutti_midi_os::{Builder, Error, PortDirection};
use tutti_midi_connection::{InputConfig, InputConnection, InputEvent, Ports};

use crate::system::{TestSystem, keyboard, port};

/// A bound that only guards a hang.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// A MIDI 1.0 note.
const NOTE: Ump = Ump::masked([0x2090_3C64, 0, 0, 0]);
const OTHER_NOTE: Ump = Ump::masked([0x2090_3E64, 0, 0, 0]);

fn connect(ports: &Ports, config: InputConfig) -> (InputConnection, Receiver<InputEvent>) {
    let (sender, events) = mpsc::channel();
    let connection = ports.connect_input(config, move |event| {
        // The test may be over.
        let _ = sender.send(event);
    });
    (connection, events)
}

/// Returns the next event in a few words.
fn next(events: &Receiver<InputEvent>) -> String {
    match events.recv_timeout(HANG_GUARD).expect("an event comes") {
        InputEvent::Opened(port) => format!("{} opened", port.name),
        InputEvent::Received { port, packet, .. } => {
            let key = (packet.words()[0] >> 8) & 0x7F;
            format!("{} sent {key}", port)
        }
        InputEvent::Closed {
            port, error: None, ..
        } => format!("{} closed", port.name),
        InputEvent::Closed {
            port,
            error: Some(error),
            ..
        } => format!("{} closed: {error}", port.name),
        InputEvent::Refused { port, error, .. } => format!("{} refused: {error}", port.name),
        InputEvent::Lost { port, losses, .. } => format!("{port} lost {}", losses.total()),
        InputEvent::Ended(error) => format!("ended: {error}"),
        event => panic!("{event:?} is unknown"),
    }
}

#[track_caller]
fn assert_silent(events: &Receiver<InputEvent>) {
    let event = events.recv_timeout(Duration::from_millis(50));
    assert!(event.is_err(), "{event:?}");
}

fn wait_until(is_done: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_done() {
        assert!(start.elapsed() < HANG_GUARD, "it takes too long");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn open_names(connection: &InputConnection) -> Vec<String> {
    let ports = connection.open_ports().into_iter();
    ports.map(|port| port.name).collect()
}

#[test]
fn every_keyboard_is_heard_also_one_plugged_in_later() {
    let system = TestSystem::default();
    let ports = system.open();
    // Before the system has listed anything.
    let (connection, events) = connect(&ports, InputConfig::default());
    let (piano, synth) = (
        keyboard(1, "Piano"),
        port(2, "Synth", PortDirection::Output),
    );
    system.list(&[piano.clone(), synth.clone()]);
    assert_eq!(next(&events), "Piano opened");
    system.play(&piano, NOTE);
    assert_eq!(next(&events), "1 sent 60");

    let drums = port(3, "Drums", PortDirection::Bidirectional);
    system.list(&[piano.clone(), synth, drums.clone()]);
    assert_eq!(next(&events), "Drums opened");
    system.play(&drums, OTHER_NOTE);
    system.play(&piano, NOTE);
    assert_eq!(next(&events), "3 sent 62");
    assert_eq!(next(&events), "1 sent 60");
    assert_eq!(open_names(&connection), ["Piano", "Drums"]);
    assert_silent(&events);
}

#[test]
fn one_keyboard_is_found_again_and_no_other_takes_its_place() {
    let system = TestSystem::default();
    let ports = system.open();
    let (piano, drums) = (keyboard(1, "Piano"), keyboard(2, "Drums"));
    system.list(&[drums.clone(), piano.clone()]);
    let config = InputConfig::port(piano.identity.clone());
    let (connection, events) = connect(&ports, config);
    assert_eq!(next(&events), "Piano opened");
    system.play(&drums, NOTE);
    system.play(&piano, OTHER_NOTE);
    assert_eq!(next(&events), "1 sent 62");

    // What it sent just before it was unplugged is not lost.
    system.push(&piano, NOTE, 1);
    system.list(std::slice::from_ref(&drums));
    assert_eq!(next(&events), "1 sent 60");
    assert_eq!(next(&events), "Piano closed");
    assert!(connection.open_ports().is_empty());

    // The system gives it another number now.
    let piano = keyboard(7, "Piano");
    system.list(&[drums, piano.clone()]);
    assert_eq!(next(&events), "Piano opened");
    system.play(&piano, NOTE);
    assert_eq!(next(&events), "7 sent 60");
    assert_eq!(connection.error().map(|error| error.to_string()), None);
}

#[test]
fn of_two_equal_keyboards_the_open_one_stays() {
    let system = TestSystem::default();
    let ports = system.open();
    let (first, second) = (keyboard(1, "Piano"), keyboard(2, "Piano"));
    system.list(std::slice::from_ref(&second));
    let config = InputConfig::port(second.identity.clone());
    let (connection, events) = connect(&ports, config);
    assert_eq!(next(&events), "Piano opened");
    system.list(&[first.clone(), second.clone()]);
    assert_silent(&events);
    assert_eq!(connection.open_ports(), [second]);

    system.list(std::slice::from_ref(&first));
    assert_eq!(next(&events), "Piano closed");
    assert_eq!(next(&events), "Piano opened");
    assert_eq!(connection.open_ports(), [first]);
}

#[test]
fn of_two_equal_keyboards_the_one_that_works_is_opened() {
    let system = TestSystem::default();
    let ports = system.open();
    let (first, second) = (keyboard(1, "Piano"), keyboard(2, "Piano"));
    system.set_busy(&first, true);
    system.list(&[first.clone(), second.clone()]);
    ports.wait_until_ready(HANG_GUARD).unwrap();
    // Nothing else wakes the thread while it tries them.
    std::thread::sleep(Duration::from_millis(50));
    let config = InputConfig::port(first.identity.clone());
    let (connection, events) = connect(&ports, config.clone());
    let refused = format!("Piano refused: {}", Error::ResourceBusy);
    assert_eq!(next(&events), refused);
    assert_eq!(next(&events), "Piano opened");
    assert_eq!(connection.open_ports(), std::slice::from_ref(&second));
    assert!(connection.refused_ports().is_empty());
    drop(connection);

    // Both fail, and the second works again.
    let system = TestSystem::default();
    let ports = system.open();
    system.set_busy(&first, true);
    system.set_busy(&second, true);
    system.list(&[first, second.clone()]);
    let (connection, events) = connect(&ports, config);
    assert_eq!(next(&events), refused);
    assert_eq!(next(&events), refused);
    system.set_busy(&second, false);
    assert_eq!(next(&events), "Piano opened");
    assert_eq!(connection.open_ports(), [second]);
}

#[test]
fn two_connections_to_one_of_two_equal_keyboards_share_it() {
    let system = TestSystem::default();
    let ports = system.open();
    let (first, second) = (keyboard(1, "Piano"), keyboard(2, "Piano"));
    let config = InputConfig::port(first.identity.clone());
    system.list(std::slice::from_ref(&second));
    let (_connection, events) = connect(&ports, config.clone());
    assert_eq!(next(&events), "Piano opened");
    // Now the other one comes first in the list.
    system.list(&[first, second.clone()]);
    wait_until(|| ports.list().len() == 2);
    let (other_connection, events) = connect(&ports, config);
    assert_eq!(next(&events), "Piano opened");
    assert_eq!(other_connection.open_ports(), [second]);
}

#[test]
fn a_device_that_takes_a_number_while_it_is_opened_has_its_own_name() {
    let system = TestSystem::default();
    system.set_open_delay(Duration::from_millis(300));
    let ports = system.open();
    let piano = keyboard(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (_connection, events) = connect(&ports, InputConfig::default());
    // The piano is being opened.
    std::thread::sleep(Duration::from_millis(100));
    system.list_replaced(&[keyboard(1, "Drums")], [piano.id]);
    assert_eq!(next(&events), "Drums opened");
}

#[test]
fn what_a_port_sends_while_it_is_opened_is_heard() {
    let system = TestSystem::default();
    system.set_first_packet(NOTE);
    let ports = system.open();
    system.list(&[keyboard(1, "Piano")]);
    let (_connection, events) = connect(&ports, InputConfig::default());
    assert_eq!(next(&events), "Piano opened");
    assert_eq!(next(&events), "1 sent 60");
}

#[test]
fn a_refusal_is_forgotten_when_the_port_opens_or_goes() {
    let system = TestSystem::default();
    let ports = system.open();
    let piano = keyboard(1, "Piano");
    system.set_busy(&piano, true);
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, InputConfig::default());
    let refused = format!("Piano refused: {}", Error::ResourceBusy);
    assert_eq!(next(&events), refused);
    system.list(&[]);
    wait_until(|| ports.list().is_empty());
    std::thread::sleep(Duration::from_millis(50));
    system.list(std::slice::from_ref(&piano));
    assert_eq!(next(&events), refused);
    system.set_busy(&piano, false);
    assert_eq!(next(&events), "Piano opened");
    drop(connection);
    let (_connection, events) = connect(&ports, InputConfig::default());
    assert_eq!(next(&events), "Piano opened");
}

#[test]
fn another_device_with_the_same_number_is_opened_at_once() {
    let system = TestSystem::default();
    let ports = system.open();
    let (_connection, events) = connect(&ports, InputConfig::default());
    system.list(&[keyboard(1, "Piano")]);
    assert_eq!(next(&events), "Piano opened");
    let drums = keyboard(1, "Drums");
    system.list_replaced(std::slice::from_ref(&drums), [drums.id]);
    assert_eq!(next(&events), "Piano closed");
    let start = Instant::now();
    assert_eq!(next(&events), "Drums opened");
    // A port that failed would be tried after a second.
    assert!(start.elapsed() < Duration::from_millis(900));
}

#[test]
fn a_keyboard_that_changes_to_midi_2_is_opened_again() {
    let system = TestSystem::default();
    let ports = system.open();
    let (connection, events) = connect(&ports, InputConfig::default());
    let piano = keyboard(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    assert_eq!(next(&events), "Piano opened");
    // A note of MIDI 2.0 from a port that speaks MIDI 1.0 does not count as sent.
    let new_note = Ump::masked([0x4090_3C00, 0xC000_0000, 0, 0]);
    system.play(&piano, new_note);
    assert_eq!(next(&events), "1 lost 1");

    let piano = piano.with_protocol(Protocol::Midi2);
    system.list(std::slice::from_ref(&piano));
    assert_eq!(next(&events), "Piano closed");
    assert_eq!(next(&events), "Piano opened");
    system.play(&piano, new_note);
    assert_eq!(next(&events), "1 sent 60");
    // That of the closed port still counts.
    assert_eq!(connection.losses().total(), 1);
}

#[test]
fn a_keyboard_in_use_is_reported_once_and_tried_again() {
    let system = TestSystem::default();
    let ports = system.open();
    let piano = keyboard(1, "Piano");
    system.set_busy(&piano, true);
    let (connection, events) = connect(&ports, InputConfig::default());
    system.list(std::slice::from_ref(&piano));
    let refused = format!("Piano refused: {}", Error::ResourceBusy);
    assert_eq!(next(&events), refused);
    let refused_ports = connection.refused_ports();
    assert!(matches!(&refused_ports[..], [(port, Error::ResourceBusy)] if *port == piano));
    // Something else changes. That is no reason to say it again.
    system.list(&[piano.clone(), keyboard(2, "Drums")]);
    assert_eq!(next(&events), "Drums opened");
    wait_until(|| system.count_refused() >= 2);
    assert_silent(&events);
    system.set_busy(&piano, false);
    assert_eq!(next(&events), "Piano opened");
    assert!(connection.error().is_none());

    // And it fails while it stays plugged in.
    system.break_port(&piano, &Error::ResourceBusy);
    let closed = format!("Piano closed: {}", Error::ResourceBusy);
    assert_eq!(next(&events), closed);
    assert_eq!(next(&events), "Piano opened");
}

#[test]
fn a_dropped_connection_closes_its_ports_and_no_others() {
    let system = TestSystem::default();
    let ports = system.open();
    let piano = keyboard(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, InputConfig::default());
    let (other_connection, other_events) = connect(&ports, InputConfig::default());
    assert_eq!(next(&events), "Piano opened");
    assert_eq!(next(&other_events), "Piano opened");
    // Some systems open a port only once.
    assert_eq!(system.count_open(&piano), 1);
    drop(connection);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(system.count_open(&piano), 1);
    system.play(&piano, NOTE);
    assert_eq!(next(&other_events), "1 sent 60");
    drop(other_connection);
    wait_until(|| system.count_open(&piano) == 0);
    // The function of the dropped one is gone, and its sender with it.
    assert_eq!(
        events.try_recv().unwrap_err(),
        mpsc::TryRecvError::Disconnected
    );
}

#[test]
fn a_connection_keeps_the_ports_open() {
    let system = TestSystem::default();
    let ports = system.open();
    assert_eq!(ports, ports.clone());
    assert_ne!(ports, TestSystem::default().open());
    let piano = keyboard(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, InputConfig::default());
    assert_eq!(next(&events), "Piano opened");
    drop(ports);
    system.play(&piano, NOTE);
    assert_eq!(next(&events), "1 sent 60");
    drop(connection);
    assert_eq!(system.count_open(&piano), 0);
}

#[test]
fn messages_say_when_they_arrived() {
    let system = TestSystem::default();
    let ports = system.open();
    let piano = keyboard(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (_connection, events) = connect(&ports, InputConfig::default());
    assert_eq!(next(&events), "Piano opened");
    std::thread::sleep(Duration::from_millis(20));
    let before = Instant::now();
    system.play(&piano, NOTE);
    let after = Instant::now();
    let Ok(InputEvent::Received { at, .. }) = events.recv_timeout(HANG_GUARD) else {
        panic!("a note comes");
    };
    // The clock of the client counts whole microseconds, and is read between two others.
    let tolerance = Duration::from_millis(5);
    assert!(at + tolerance >= before && at <= after + tolerance);
}

#[test]
fn a_function_that_panics_ends_only_its_own_connection() {
    let system = TestSystem::default();
    let ports = system.open();
    let piano = keyboard(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let connection = ports.connect_input(InputConfig::default(), |event| {
        assert!(!matches!(event, InputEvent::Received { .. }), "a test");
    });
    let (_other_connection, events) = connect(&ports, InputConfig::default());
    assert_eq!(next(&events), "Piano opened");
    wait_until(|| connection.open_ports().len() == 1);
    system.play(&piano, NOTE);
    assert_eq!(next(&events), "1 sent 60");
    assert!(matches!(connection.error(), Some(Error::Panicked)));
    wait_until(|| connection.open_ports().is_empty());
    system.play(&piano, NOTE);
    assert_eq!(next(&events), "1 sent 60");
}

#[test]
fn a_port_is_closed_if_the_function_panics_when_it_opens() {
    let system = TestSystem::default();
    let ports = system.open();
    let piano = keyboard(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let connection = ports.connect_input(InputConfig::default(), |_| panic!("a test"));
    wait_until(|| connection.error().is_some());
    wait_until(|| system.count_opened() == 1 && system.count_open(&piano) == 0);
}

#[test]
fn a_port_that_ends_at_once_is_opened_less_and_less_often() {
    let system = TestSystem::default();
    system.set_flapping();
    let ports = system.open();
    system.list(&[keyboard(1, "Piano")]);
    let (_connection, events) = connect(&ports, InputConfig::default());
    for _ in 0..2 {
        // The second time is at once, as the port may have been gone for a moment.
        assert_eq!(next(&events), "Piano opened");
        assert_eq!(next(&events), "Piano closed");
    }
    // Then after two seconds, and after four.
    std::thread::sleep(Duration::from_millis(1_000));
    assert_eq!(system.count_opened(), 2);
    assert_eq!(next(&events), "Piano opened");
}

#[test]
fn a_system_that_hangs_does_not_hold_up_the_app() {
    let system = TestSystem::default();
    system.set_open_delay(Duration::from_secs(4));
    let ports = system.open();
    system.list(&[keyboard(1, "Piano"), keyboard(2, "Drums")]);
    let (connection, _events) = connect(&ports, InputConfig::default());
    std::thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    drop((ports, connection));
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(system.count_opened(), 0);
    // The second port is not opened any more.
    std::thread::sleep(Duration::from_secs(8));
    assert_eq!(system.count_opened(), 1);
}

#[test]
fn a_system_that_closes_slowly_does_not_hold_up_the_app() {
    let system = TestSystem::default();
    system.set_close_delay(Duration::from_secs(5));
    let ports = system.open_with(Builder::new().close_timeout(Duration::from_secs(10)));
    system.list(&[keyboard(1, "Piano")]);
    let (connection, events) = connect(&ports, InputConfig::default());
    assert_eq!(next(&events), "Piano opened");
    let start = Instant::now();
    drop((ports, connection));
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn a_system_that_fails_ends_every_connection() {
    let system = TestSystem::default();
    let ports = system.open();
    system.list(&[keyboard(1, "Piano")]);
    let (connection, events) = connect(&ports, InputConfig::default());
    assert_eq!(next(&events), "Piano opened");
    system.fail(Error::PermissionDenied);
    let closed = format!("Piano closed: {}", Error::PermissionDenied);
    assert_eq!(next(&events), closed);
    let ended = format!("ended: {}", Error::PermissionDenied);
    assert_eq!(next(&events), ended);
    assert!(matches!(connection.error(), Some(Error::PermissionDenied)));
    assert!(matches!(ports.error(), Some(Error::PermissionDenied)));
    assert!(connection.open_ports().is_empty());
    // One that comes too late hears it too, and not on the thread that connects it.
    let this_thread = std::thread::current().id();
    let (sender, threads) = mpsc::channel();
    let connection = ports.connect_input(InputConfig::default(), move |event| {
        assert!(matches!(event, InputEvent::Ended(Error::PermissionDenied)));
        sender.send(std::thread::current().id()).unwrap();
    });
    assert_ne!(threads.recv_timeout(HANG_GUARD).unwrap(), this_thread);
    assert!(matches!(connection.error(), Some(Error::PermissionDenied)));
}

#[test]
fn an_app_waits_for_the_list_of_ports() {
    let system = TestSystem::default();
    let ports = system.open();
    let error = ports.wait_until_ready(Duration::from_millis(1));
    assert!(matches!(error, Err(Error::TimedOut { .. })));
    let piano = keyboard(1, "Piano");
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| {
            ports.wait_until_ready(HANG_GUARD).unwrap();
            ports.list()
        });
        system.list(std::slice::from_ref(&piano));
        assert_eq!(waiting.join().unwrap(), [piano]);
    });

    // A failure after that is an error too.
    system.fail(Error::PermissionDenied);
    let error = ports.wait_until_ready(HANG_GUARD);
    assert!(matches!(error, Err(Error::PermissionDenied)));

    // The queue is too short for the events of all ports.
    let system = TestSystem::default();
    let ports = system.open_with(Builder::new().event_capacity(2));
    system.list(&[keyboard(1, "Piano"), keyboard(2, "Drums")]);
    ports.wait_until_ready(HANG_GUARD).unwrap();

    let system = TestSystem::default();
    let ports = system.open();
    system.fail(Error::PermissionDenied);
    let error = ports.wait_until_ready(HANG_GUARD);
    assert!(matches!(error, Err(Error::PermissionDenied)));
}

#[test]
fn messages_that_come_too_fast_are_counted() {
    let system = TestSystem::default();
    let ports = system.open_with(Builder::new().event_capacity(4));
    let piano = keyboard(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (started, has_started) = mpsc::channel();
    let (go_on, may_go_on) = mpsc::channel::<()>();
    let (reported, reports) = mpsc::channel();
    let connection = ports.connect_input(InputConfig::default(), move |event| {
        if let InputEvent::Lost { losses, .. } = event {
            reported.send(losses.total()).unwrap();
        }
        if matches!(event, InputEvent::Received { .. }) {
            started.send(()).unwrap();
            may_go_on.recv().unwrap();
        }
    });
    wait_until(|| connection.open_ports().len() == 1);
    std::thread::scope(|scope| {
        scope.spawn(|| system.play(&piano, NOTE));
        has_started.recv_timeout(HANG_GUARD).unwrap();
        // The function has the first. Four can wait, and two cannot.
        let sinks = scope.spawn(|| system.push(&piano, NOTE, 6));
        sinks.join().unwrap();
        for _ in 0..5 {
            go_on.send(()).unwrap();
        }
        // It waits for the function, which has the rest first.
        system.notify(&piano);
    });
    assert_eq!(connection.losses().total(), 2);
    assert_eq!(reports.try_iter().collect::<Vec<_>>(), [2]);
    // One that comes later did not lose them.
    let (later, _events) = connect(&ports, InputConfig::default());
    wait_until(|| later.open_ports().len() == 1);
    assert_eq!(later.losses().total(), 0);
}

#[cfg(feature = "serde")]
#[test]
fn the_choice_of_a_keyboard_can_be_saved() {
    let piano = keyboard(1, "Piano");
    for config in [InputConfig::default(), InputConfig::port(piano.identity)] {
        let saved = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<InputConfig>(&saved).unwrap(), config);
    }
}
