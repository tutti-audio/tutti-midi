use std::mem::ManuallyDrop;
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_connection::tutti_midi_os::{Builder, Error, Port, PortDirection};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{
    InputConfig, InputEvent, OutputConfig, OutputConnection, OutputEvent, Ports,
};

use crate::system::{FaultySystem, SendFailure, keyboard, port};
use crate::{
    HANG_GUARD, assert_silent, midi2_note, note, note_end, other_note, reserved_midi2, wait_until,
};

/// A call that must not wait is much quicker than this, and what it must not wait for takes longer.
const NO_WAIT: Duration = Duration::from_secs(1);

fn synth(id: u64, name: &str) -> Port {
    port(id, name, PortDirection::Output)
}

fn connect(ports: &Ports, port: &Port) -> (OutputConnection, Receiver<OutputEvent>) {
    let (sender, events) = mpsc::channel();
    let config = OutputConfig::port(port);
    let connection = ports.connect_output(config, move |event| {
        // The test may be over.
        let _ = sender.send(event);
    });
    (connection, events)
}

/// Returns the next event in a few words.
fn next(events: &Receiver<OutputEvent>) -> String {
    match events.recv_timeout(HANG_GUARD).expect("an event comes") {
        OutputEvent::Opened(port) => format!("{} opened", port.name),
        OutputEvent::Closed {
            port, error: None, ..
        } => format!("{} closed", port.name),
        OutputEvent::Closed {
            port,
            error: Some(error),
            ..
        } => format!("{} closed: {error}", port.name),
        OutputEvent::NotOpened { port, error, .. } => format!("{} not opened: {error}", port.name),
        OutputEvent::Missing => "missing".into(),
        OutputEvent::Ended(error) => format!("ended: {error}"),
        event => panic!("{event:?} is unknown"),
    }
}

#[track_caller]
fn send(connection: &OutputConnection, packet: Ump) {
    connection.send_at(Instant::now(), &[packet]).unwrap();
}

#[track_caller]
fn assert_disconnected(connection: &OutputConnection) {
    let packets = [note(), other_note()];
    let error = connection.send_at(Instant::now(), &packets);
    let Err(TrySendError::Disconnected(returned)) = error else {
        panic!("{error:?}");
    };
    assert_eq!(returned, packets);
}

fn open_name(connection: &OutputConnection) -> Option<String> {
    connection.open_port().map(|port| port.name)
}

#[test]
fn a_synthesizer_is_found_again_and_no_other_port_takes_its_place() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (piano, drums) = (synth(1, "Piano"), synth(2, "Drums"));
    // It does not take anything: it only sends to the computer.
    let source = keyboard(3, "Piano");
    // Before the system has listed anything.
    let (connection, events) = connect(&ports, &piano);
    assert_disconnected(&connection);
    system.list(&[source.clone(), drums.clone()]);
    assert_eq!(next(&events), "missing");
    assert_silent(&events);
    assert_eq!(open_name(&connection), None);

    system.list(&[source.clone(), drums.clone(), piano.clone()]);
    assert_eq!(next(&events), "Piano opened");
    assert_eq!(open_name(&connection).as_deref(), Some("Piano"));
    send(&connection, note());
    assert_eq!(system.delivered(&piano), [note()]);
    assert_eq!(system.count_opened_outputs(), 1);

    system.list(std::slice::from_ref(&drums));
    assert_eq!(next(&events), "Piano closed");
    assert_eq!(next(&events), "missing");
    assert_disconnected(&connection);
    assert_eq!(open_name(&connection), None);

    // The system gives it another number now.
    let piano = synth(7, "Piano");
    system.list(&[drums.clone(), piano.clone()]);
    assert_eq!(next(&events), "Piano opened");
    send(&connection, other_note());
    // The end of the note that was on when it went comes first.
    assert_eq!(system.delivered(&piano), [note_end(), other_note()]);
    assert!(system.delivered(&drums).is_empty());
    assert!(connection.error().is_none());
}

#[test]
fn a_time_is_kept_and_one_that_has_passed_means_now() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    // The clock of the client has been running for a while, so a time is not one from its start.
    std::thread::sleep(Duration::from_secs(1));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");

    let ahead = Duration::from_secs(2);
    connection
        .send_at(Instant::now() + ahead, &[note()])
        .unwrap();
    let past = Instant::now() - Duration::from_secs(60);
    connection.send_at(past, &[other_note()]).unwrap();
    assert_eq!(system.delivered(&piano), [other_note()]);
    let times = system.times_ahead(&piano);
    let tolerance = Duration::from_millis(500);
    assert!(times[0] > ahead - tolerance && times[0] < ahead + Duration::from_millis(5));
    assert_eq!(times[1], Duration::ZERO);
}

#[test]
fn a_port_is_open_once_for_all_connections() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    let (other_connection, other_events) = connect(&ports, &piano);
    assert_eq!(next(&other_events), "Piano opened");
    // Some systems open a port only once.
    assert_eq!(system.count_opened_outputs(), 1);
    drop(connection);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(system.count_open_outputs(&piano), 1);
    send(&other_connection, note());
    assert_eq!(system.delivered(&piano), [note()]);
    drop(other_connection);
    wait_until(|| system.count_open_outputs(&piano) == 0);
    // The function of the dropped one is gone, and its sender with it.
    assert_eq!(
        events.try_recv().unwrap_err(),
        mpsc::TryRecvError::Disconnected
    );
}

#[test]
fn an_input_and_an_output_of_one_port_do_not_disturb_each_other() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = port(1, "Piano", PortDirection::Bidirectional);
    system.set_busy_for_output(&piano, true);
    system.list(std::slice::from_ref(&piano));
    let (sender, heard) = mpsc::channel();
    let input = ports.connect_input(InputConfig::default(), move |event| {
        sender.send(matches!(event, InputEvent::Opened(_))).unwrap();
    });
    assert!(heard.recv_timeout(HANG_GUARD).unwrap(), "it opens");
    let (connection, events) = connect(&ports, &piano);
    let not_opened = format!("Piano not opened: {}", Error::ResourceBusy);
    assert_eq!(next(&events), not_opened);
    assert!(input.ports_not_opened().is_empty());

    // It is said once, and the port is tried again.
    wait_until(|| system.count_not_opened() >= 2);
    assert_silent(&events);
    assert!(
        matches!(&connection.ports_not_opened()[..], [(port, Error::ResourceBusy)] if *port == piano)
    );
    system.set_busy_for_output(&piano, false);
    assert_eq!(next(&events), "Piano opened");
    assert!(connection.ports_not_opened().is_empty());
    assert_eq!(input.open_ports(), std::slice::from_ref(&piano));
}

#[test]
fn what_arrives_does_not_wait_for_a_slow_send() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (piano, keys) = (synth(1, "Piano"), keyboard(2, "Keys"));
    system.list(&[piano.clone(), keys.clone()]);
    let (sender, arrived) = mpsc::channel();
    let _input = ports.connect_input(InputConfig::default(), move |event| {
        // The test may be over.
        let _ = sender.send(event);
    });
    let event = arrived.recv_timeout(HANG_GUARD).unwrap();
    assert!(matches!(event, InputEvent::Opened(_)), "{event:?}");
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");

    system.set_send_delay(Duration::from_secs(3));
    std::thread::scope(|scope| {
        scope.spawn(|| send(&connection, note()));
        // The note is being sent.
        std::thread::sleep(Duration::from_millis(100));
        let start = Instant::now();
        system.play(&keys, other_note());
        assert!(start.elapsed() < NO_WAIT);
        let event = arrived.try_recv().unwrap();
        assert!(matches!(event, InputEvent::Received { .. }), "{event:?}");
    });
}

#[test]
fn of_two_equal_synthesizers_the_one_that_works_is_opened_and_stays() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (first, second) = (synth(1, "Piano"), synth(2, "Piano"));
    system.set_busy(&first, true);
    system.list(&[first.clone(), second.clone()]);
    let (connection, events) = connect(&ports, &first);
    let not_opened = format!("Piano not opened: {}", Error::ResourceBusy);
    assert_eq!(next(&events), not_opened);
    assert_eq!(next(&events), "Piano opened");
    assert_eq!(connection.open_port(), Some(second.clone()));
    assert!(connection.ports_not_opened().is_empty());

    system.set_busy(&first, false);
    assert_silent(&events);
    assert_eq!(connection.open_port(), Some(second));
}

#[test]
fn what_was_sent_before_a_drop_still_comes_out() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    let at = Instant::now() + Duration::from_millis(1_500);
    connection.send_at(at, &[note()]).unwrap();
    let start = Instant::now();
    drop(connection);
    // The thread waits for the packet, not the app.
    assert!(start.elapsed() < NO_WAIT);
    assert!(system.delivered(&piano).is_empty());
    wait_until(|| system.count_open_outputs(&piano) == 0);
    assert_eq!(system.delivered(&piano), [note(), note_end()]);
}

#[test]
fn dropping_everything_waits_for_what_is_scheduled() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    let at = Instant::now() + Duration::from_millis(300);
    connection.send_at(at, &[note()]).unwrap();
    drop((ports, connection));
    assert_eq!(system.delivered(&piano), [note(), note_end()]);
}

#[test]
fn an_output_that_closes_slowly_does_not_hold_up_the_app() {
    let system = FaultySystem::default();
    system.set_output_close_delay(Duration::from_secs(5));
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    let start = Instant::now();
    drop((ports, connection));
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn sending_does_not_wait_while_another_port_is_opened_or_closed() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (piano, drums) = (synth(1, "Piano"), synth(2, "Drums"));
    system.list(&[piano.clone(), drums.clone()]);
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");

    system.set_open_delay(Duration::from_secs(3));
    let (other_connection, other_events) = connect(&ports, &drums);
    // The drums are being opened.
    std::thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    send(&connection, note());
    assert_disconnected(&other_connection);
    assert!(start.elapsed() < NO_WAIT);
    assert_eq!(next(&other_events), "Drums opened");

    system.set_output_close_delay(Duration::from_secs(3));
    drop(other_connection);
    // The drums are being closed.
    std::thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    send(&connection, other_note());
    // A port is closed with no lock taken, so a look at a connection does not wait either.
    assert_eq!(open_name(&connection).as_deref(), Some("Piano"));
    assert!(start.elapsed() < NO_WAIT);
    assert_eq!(system.count_open_outputs(&drums), 1);
    assert_eq!(system.delivered(&piano), [note(), other_note()]);
}

#[test]
fn sending_does_not_wait_for_a_function_of_the_app() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (started, has_started) = mpsc::channel();
    let (go_on, may_go_on) = mpsc::channel::<()>();
    let config = OutputConfig::port(&piano);
    let connection = Arc::new(ports.connect_output(config, move |_| {
        started.send(()).unwrap();
        // Until the test lets it, or has failed.
        let _ = may_go_on.recv();
    }));
    has_started.recv_timeout(HANG_GUARD).unwrap();
    let (sent, has_sent) = mpsc::channel();
    let sender = Arc::clone(&connection);
    let thread = std::thread::spawn(move || {
        send(&sender, note());
        sent.send(()).unwrap();
    });
    has_sent.recv_timeout(HANG_GUARD).expect("it does not wait");
    assert_eq!(system.delivered(&piano), [note()]);
    drop(go_on);
    thread.join().unwrap();
}

/// A keyboard played through to a synthesizer: the input's function sends.
#[test]
fn a_function_of_an_input_can_send_also_as_the_output_fails() {
    for failure in [SendFailure::Reported, SendFailure::Unreported] {
        let system = FaultySystem::default();
        let ports = system.open();
        let (keys, piano) = (keyboard(1, "Keys"), synth(2, "Piano"));
        system.list(&[keys.clone(), piano.clone()]);
        let (connection, events) = connect(&ports, &piano);
        assert_eq!(next(&events), "Piano opened");
        let (sent, results) = mpsc::channel();
        let input = ports.connect_input(InputConfig::default(), move |event| {
            if let InputEvent::Received { packet, at, .. } = event {
                let result = connection.send_at(at, &[packet]);
                sent.send(result.is_ok()).unwrap();
            }
        });
        // If the call hangs, a drop of the input would wait for it, and the test would not fail.
        let input = ManuallyDrop::new(input);
        wait_until(|| input.open_ports().len() == 1);
        system.play(&keys, note());
        assert!(results.recv_timeout(HANG_GUARD).unwrap());
        assert_eq!(system.delivered(&piano), [note()]);

        system.fail_next_send(failure);
        // On a thread, so that a call that hangs fails the test.
        let played = (system.clone(), keys.clone());
        std::thread::spawn(move || played.0.play(&played.1, other_note()));
        assert!(!results.recv_timeout(HANG_GUARD).expect("it returns"));
        let closed = next(&events);
        assert!(closed.starts_with("Piano closed: "), "{closed}");
        assert_eq!(next(&events), "Piano opened");
        drop(ManuallyDrop::into_inner(input));
    }
}

#[test]
fn a_function_of_an_output_can_send_also_as_the_output_fails() {
    for failure in [SendFailure::Reported, SendFailure::Unreported] {
        let system = FaultySystem::default();
        let ports = system.open();
        let piano = synth(1, "Piano");
        let own: Arc<OnceLock<Weak<OutputConnection>>> = Arc::default();
        let (sent, results) = mpsc::channel();
        let config = OutputConfig::port(&piano);
        let connection = Arc::new(ports.connect_output(config, {
            let own = Arc::clone(&own);
            move |event| {
                if matches!(event, OutputEvent::Opened(_)) {
                    let connection = own.get().and_then(Weak::upgrade).unwrap();
                    let result = connection.send_at(Instant::now(), &[note()]);
                    let _ = sent.send(result.is_ok());
                }
            }
        }));
        own.set(Arc::downgrade(&connection)).unwrap();
        system.fail_next_send(failure);
        system.list(std::slice::from_ref(&piano));
        assert!(!results.recv_timeout(HANG_GUARD).expect("it returns"));
        // It is opened again, and then the send works.
        assert!(results.recv_timeout(HANG_GUARD).unwrap());
        assert_eq!(system.delivered(&piano), [note()]);
        assert!(connection.error().is_none());
    }
}

#[test]
fn a_port_that_fails_is_closed_and_opened_again() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    // The thread has nothing to do any more.
    assert_silent(&events);
    // Nothing else tells of it than the call of the system.
    system.break_output(&piano, &Error::PermissionDenied);
    let closed = format!("Piano closed: {}", Error::PermissionDenied);
    assert_eq!(next(&events), closed);
    assert_eq!(next(&events), "Piano opened");
    send(&connection, note());
    assert_eq!(system.delivered(&piano), [note()]);
}

#[test]
fn a_port_that_ends_while_it_is_sent_to_is_opened_again() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    // The thread has nothing to do any more, and only the send learns of it.
    assert_silent(&events);
    system.fail_next_send(SendFailure::Unreported);
    assert_disconnected(&connection);
    let closed = format!("Piano closed: {}", Error::Closed);
    assert_eq!(next(&events), closed);
    assert_eq!(next(&events), "Piano opened");
    send(&connection, note());
    assert_eq!(system.delivered(&piano), [note()]);
}

#[test]
fn a_full_port_gives_the_packets_back() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    system.set_full(&piano, true);
    let error = connection.send_at(Instant::now(), &[note(), other_note()]);
    assert!(
        matches!(&error, Err(TrySendError::Full(packets)) if *packets == [note(), other_note()])
    );
    system.set_full(&piano, false);
    send(&connection, note());
    assert_silent(&events);
}

#[test]
fn a_port_that_changes_to_midi_2_is_opened_again_and_loses_nothing() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    let at = Instant::now() + Duration::from_millis(200);
    connection.send_at(at, &[note()]).unwrap();
    send(&connection, reserved_midi2());
    assert_eq!(connection.losses().total(), 1);

    let piano = piano.with_protocol(Protocol::Midi2);
    system.list(std::slice::from_ref(&piano));
    assert_eq!(next(&events), "Piano closed");
    assert_eq!(next(&events), "Piano opened");
    // The end of the MIDI 1.0 note is now a MIDI 2.0 Note Off, of velocity 64 as before.
    let end = Ump::masked([0x4080_3C00, 0x8000_0000, 0, 0]);
    assert_eq!(system.delivered(&piano), [note(), end]);
    send(&connection, midi2_note());
    assert_eq!(system.delivered(&piano), [note(), end, midi2_note()]);
    // That of the closed port still counts.
    assert_eq!(connection.losses().total(), 1);
}

#[test]
fn what_a_close_gives_up_on_is_counted() {
    let system = FaultySystem::default();
    let builder = Builder::new().close_timeout(Duration::from_millis(50));
    let ports = system.open_with(builder);
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    let at = Instant::now() + Duration::from_secs(60);
    connection.send_at(at, &[note(), other_note()]).unwrap();
    system.list(&[piano.with_protocol(Protocol::Midi2)]);
    assert_eq!(next(&events), "Piano closed");
    assert_eq!(next(&events), "Piano opened");
    // The two notes. Their ends go to the port of MIDI 2.0.
    assert_eq!(connection.losses().total(), 2);
}

#[test]
fn losses_count_from_when_a_connection_knew_the_port() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    send(&connection, reserved_midi2());
    let (later, later_events) = connect(&ports, &piano);
    assert_eq!(next(&later_events), "Piano opened");
    assert_eq!(later.losses().total(), 0);
    // On a shared port, each counts what all of them lose.
    send(&later, reserved_midi2());
    assert_eq!(connection.losses().total(), 2);
    assert_eq!(later.losses().total(), 1);

    system.list(&[]);
    assert_eq!(next(&events), "Piano closed");
    assert_eq!(next(&events), "missing");
    system.list(std::slice::from_ref(&piano));
    assert_eq!(next(&events), "Piano opened");
    send(&connection, reserved_midi2());
    assert_eq!(connection.losses().total(), 3);
}

#[test]
fn a_function_that_panics_ends_only_its_own_connection() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    let config = OutputConfig::port(&piano);
    let connection = ports.connect_output(config, |_| panic!("a test"));
    let (other_connection, events) = connect(&ports, &piano);
    system.list(std::slice::from_ref(&piano));
    assert_eq!(next(&events), "Piano opened");
    wait_until(|| connection.error().is_some());
    assert!(matches!(connection.error(), Some(Error::Panicked)));
    assert_disconnected(&connection);
    send(&other_connection, note());
    assert_eq!(system.delivered(&piano), [note()]);
    assert_eq!(system.count_open_outputs(&piano), 1);
    drop(other_connection);
    // The one that has ended does not keep it open.
    wait_until(|| system.count_open_outputs(&piano) == 0);
    assert_eq!(connection.open_port(), None);
}

#[test]
fn a_system_that_fails_ends_every_connection() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), "Piano opened");
    system.fail(Error::PermissionDenied);
    let closed = format!("Piano closed: {}", Error::PermissionDenied);
    assert_eq!(next(&events), closed);
    let ended = format!("ended: {}", Error::PermissionDenied);
    assert_eq!(next(&events), ended);
    assert!(matches!(connection.error(), Some(Error::PermissionDenied)));
    assert_disconnected(&connection);
    assert_eq!(connection.open_port(), None);

    let (connection, events) = connect(&ports, &piano);
    assert_eq!(next(&events), ended);
    assert_disconnected(&connection);
}

#[test]
fn a_device_that_takes_a_number_while_it_is_opened_is_not_sent_to() {
    let system = FaultySystem::default();
    system.set_open_delay(Duration::from_secs(1));
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (connection, events) = connect(&ports, &piano);
    // The piano is being opened.
    std::thread::sleep(Duration::from_millis(100));
    let drums = synth(1, "Drums");
    system.list_replaced(std::slice::from_ref(&drums), [piano.id]);
    assert_silent(&events);
    wait_until(|| system.count_opened_outputs() == 1);
    wait_until(|| system.count_open_outputs(&drums) == 0);
    assert_disconnected(&connection);
}

#[test]
fn a_connection_can_be_used_from_any_thread() {
    fn assert_send_and_sync<T: Send + Sync>() {}
    assert_send_and_sync::<OutputConnection>();
}

#[cfg(feature = "serde")]
#[test]
fn the_choice_of_a_synthesizer_can_be_saved() {
    let config = OutputConfig::port(&synth(1, "Piano"));
    let saved = serde_json::to_string(&config).unwrap();
    assert_eq!(
        serde_json::from_str::<OutputConfig>(&saved).unwrap(),
        config
    );
}
