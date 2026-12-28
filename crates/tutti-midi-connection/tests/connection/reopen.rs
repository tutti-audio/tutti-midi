//! A connection that is told to open its ports again.

use std::sync::mpsc::{self, Receiver, Sender, TrySendError};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::{Error, Port, PortDirection};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{
    ConnectionState, InputConfig, InputConnection, InputEvent, OutputConfig, OutputConnection,
    OutputEvent, Ports,
};

use crate::system::{FaultySystem, keyboard, port};
use crate::{HANG_GUARD, assert_silent, note, note_end, wait_for_outputs_to_apply, wait_until};

fn synth() -> Port {
    port(1, "Piano", PortDirection::Output)
}

/// An output event in a few words.
fn describe(event: &OutputEvent) -> String {
    match event {
        OutputEvent::Opened(_) => "opened".into(),
        OutputEvent::Closed { error: None, .. } => "closed".into(),
        OutputEvent::NotOpened { error, .. } => format!("not opened: {error:?}"),
        OutputEvent::Missing => "missing".into(),
        event => format!("{event:?}"),
    }
}

fn connect(ports: &Ports, port: &Port) -> (OutputConnection, Receiver<String>) {
    let (sender, events) = mpsc::channel();
    let config = OutputConfig::port(port);
    let connection = ports.connect_output(config, move |event| {
        // The test may be over.
        let _ = sender.send(describe(&event));
    });
    (connection, events)
}

#[track_caller]
fn next<E>(events: &Receiver<E>) -> E {
    events.recv_timeout(HANG_GUARD).expect("an event comes")
}

/// Keeps the thread of `Ports` in the function of a connection, until what is returned is sent
/// to or dropped.
fn block_thread(ports: &Ports) -> (OutputConnection, Sender<()>) {
    let (entered, is_entered) = mpsc::channel();
    let (release, is_released) = mpsc::channel::<()>();
    let identity = tutti_midi_connection::tutti_midi_os::OsPortIdentity::Other("none".to_owned());
    let absent = tutti_midi_connection::tutti_midi_os::SavedPort::new(identity, "none");
    let connection = ports.connect_output(OutputConfig::port(absent), move |_| {
        let _ = entered.send(());
        let _ = is_released.recv_timeout(HANG_GUARD);
    });
    next(&is_entered);
    (connection, release)
}

/// A piano that is open, and a note that is on.
fn playing_rig() -> (FaultySystem, Ports, OutputConnection, Receiver<String>) {
    let system = FaultySystem::default();
    let ports = system.open();
    system.list(&[synth()]);
    let (connection, events) = connect(&ports, &synth());
    assert_eq!(next(&events), "opened");
    connection.send_at(Instant::now(), &[note()]).unwrap();
    (system, ports, connection, events)
}

#[test]
fn an_open_port_is_closed_and_opened_again() {
    let (system, _ports, connection, events) = playing_rig();
    connection.reopen();
    assert_eq!(next(&events), "closed");
    assert_eq!(next(&events), "opened");
    assert_eq!(system.open_count(&synth()), 2);
    assert_eq!(system.delivered(&synth()), [note(), note_end()]);
    assert_eq!(connection.losses().total(), 0);
}

#[test]
fn notes_are_ended_before_the_port_is_left() {
    let (system, _ports, connection, events) = playing_rig();
    // It cannot be opened again, so what it got, it got before.
    system.set_busy(&synth(), true);
    connection.reopen();
    assert_eq!(next(&events), "closed");
    assert_eq!(next(&events), "not opened: ResourceBusy");
    assert_eq!(system.delivered(&synth()), [note(), note_end()]);
}

#[test]
fn a_port_that_another_connection_uses_stays_open() {
    let (system, ports, connection, events) = playing_rig();
    let (_other, other_events) = connect(&ports, &synth());
    assert_eq!(next(&other_events), "opened");
    connection.reopen();
    assert_eq!(next(&events), "closed");
    assert_eq!(next(&events), "opened");
    assert_silent(&other_events);
    assert_eq!(system.open_count(&synth()), 1);
    assert_eq!(system.delivered(&synth()), [note(), note_end()]);
}

#[test]
fn a_port_that_all_its_connections_leave_at_once_is_closed_once() {
    let (system, ports, connection, events) = playing_rig();
    let (other, other_events) = connect(&ports, &synth());
    assert_eq!(next(&other_events), "opened");
    let (_blocker, release) = block_thread(&ports);
    connection.reopen();
    other.reopen();
    drop(release);
    for events in [&events, &other_events] {
        assert_eq!(next(events), "closed");
        assert_eq!(next(events), "opened");
    }
    assert_eq!(system.open_count(&synth()), 2);
}

#[test]
fn on_a_port_that_stays_open_nothing_passes_the_ends() {
    let (system, ports, connection, events) = playing_rig();
    let (_other, other_events) = connect(&ports, &synth());
    assert_eq!(next(&other_events), "opened");
    let later = Instant::now() + Duration::from_secs(60);
    connection.send_at(later, &[note()]).unwrap();
    connection.reopen();
    assert_eq!(next(&events), "closed");
    assert_eq!(next(&events), "opened");
    connection.send_at(Instant::now(), &[note()]).unwrap();
    let scheduled = system.scheduled(&synth());
    let packets: Vec<_> = scheduled.iter().map(|&(_, packet)| packet).collect();
    let after = &packets[packets.len() - 3..];
    assert_eq!(after, [note_end(), note_end(), note()]);
    assert!(scheduled[scheduled.len() - 1].0 >= scheduled[scheduled.len() - 2].0);
}

#[test]
fn several_calls_before_the_thread_gets_to_it_are_one() {
    let (_system, ports, connection, events) = playing_rig();
    let (_blocker, release) = block_thread(&ports);
    for _ in 0..3 {
        connection.reopen();
    }
    // From the call on, while the thread has not got to it.
    let state = connection.state();
    assert!(matches!(state, ConnectionState::Opening), "{state:?}");
    let result = connection.send_at(Instant::now(), &[note()]);
    assert!(
        matches!(result, Err(TrySendError::Disconnected(_))),
        "{result:?}"
    );
    drop(release);
    assert_eq!(next(&events), "closed");
    assert_eq!(next(&events), "opened");
    assert_silent(&events);
    let state = connection.state();
    assert!(matches!(state, ConnectionState::Running), "{state:?}");
}

#[test]
fn what_did_not_open_is_tried_now_and_said_again() {
    let system = FaultySystem::default();
    let ports = system.open();
    system.set_busy(&synth(), true);
    system.list(&[synth()]);
    let (connection, events) = connect(&ports, &synth());
    assert_eq!(next(&events), "not opened: ResourceBusy");
    let (_blocker, release) = block_thread(&ports);
    // Only an open that is tried after the call can give this.
    system.refuse_to_open(&synth(), Error::PermissionDenied);
    connection.reopen();
    let state = connection.state();
    assert!(matches!(state, ConnectionState::Opening), "{state:?}");
    drop(release);
    assert_eq!(next(&events), "not opened: PermissionDenied");
    system.set_busy(&synth(), false);
    connection.reopen();
    assert_eq!(next(&events), "opened");
}

#[test]
fn nothing_is_said_or_done_while_no_port_is_there() {
    let system = FaultySystem::default();
    let ports = system.open();
    system.list(&[]);
    let (connection, events) = connect(&ports, &synth());
    assert_eq!(next(&events), "missing");
    let (blocker, release) = block_thread(&ports);
    connection.reopen();
    let state = connection.state();
    assert!(matches!(state, ConnectionState::Lost(None)), "{state:?}");
    drop(release);
    drop(blocker);
    wait_for_outputs_to_apply(&ports);
    assert!(events.try_recv().is_err());
}

#[test]
fn nothing_is_done_once_the_connection_has_ended() {
    let system = FaultySystem::default();
    let ports = system.open();
    system.set_busy(&synth(), true);
    system.list(&[synth()]);
    let connection = ports.connect_output(OutputConfig::port(&synth()), |_| panic!("it ends"));
    wait_until(|| matches!(connection.state(), ConnectionState::Ended(_)));
    let not_opened = connection.ports_not_opened();
    assert_eq!(not_opened.len(), 1, "{not_opened:?}");
    system.set_busy(&synth(), false);
    connection.reopen();
    let state = connection.state();
    assert!(matches!(state, ConnectionState::Ended(_)), "{state:?}");
    wait_for_outputs_to_apply(&ports);
    assert_eq!(connection.ports_not_opened().len(), 1);
    assert_eq!(system.open_count(&synth()), 0);
}

#[test]
fn an_input_opens_all_its_ports_again_from_its_own_function() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = [keyboard(2, "Keys"), keyboard(3, "Pads")];
    system.list(&keys);
    let (sender, events) = mpsc::channel();
    let own: Arc<OnceLock<InputConnection>> = Arc::default();
    let in_function = Arc::clone(&own);
    let connection = ports.connect_input(InputConfig::default(), move |event| match event {
        InputEvent::Opened(port) => {
            let _ = sender.send(format!("{} opened", port.name));
        }
        InputEvent::Closed {
            port, error: None, ..
        } => {
            let _ = sender.send(format!("{} closed", port.name));
        }
        InputEvent::Received { .. } => {
            if let Some(own) = in_function.get() {
                own.reopen();
            }
        }
        event => {
            let _ = sender.send(format!("{event:?}"));
        }
    });
    assert!(own.set(connection).is_ok());
    let mut opened = [next(&events), next(&events)];
    opened.sort();
    assert_eq!(opened, ["Keys opened", "Pads opened"]);
    system.play(&keys[0], note());
    let mut again: Vec<_> = (0..4).map(|_| next(&events)).collect();
    again.sort();
    assert_eq!(
        again,
        ["Keys closed", "Keys opened", "Pads closed", "Pads opened"]
    );
    assert_eq!(system.open_count(&keys[1]), 2);
}
