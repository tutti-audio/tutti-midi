//! When a connection says that its port is missing.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock, Weak};

use tutti_midi_connection::tutti_midi_os::{Error, Port, PortDirection};
use tutti_midi_connection::{
    ConnectionState, InputConfig, InputConnection, InputEvent, OutputConfig, OutputConnection,
    OutputEvent, Ports,
};

use crate::system::{FaultySystem, keyboard, port};
use crate::{HANG_GUARD, assert_silent};

fn synth(id: u64, name: &str) -> Port {
    port(id, name, PortDirection::Output)
}

fn describe(event: &InputEvent) -> String {
    match event {
        InputEvent::Opened(_) => "opened".into(),
        InputEvent::Missing => "missing".into(),
        InputEvent::Closed { error: None, .. } => "closed".into(),
        InputEvent::Closed { .. } => "broke".into(),
        InputEvent::NotOpened { .. } => "not opened".into(),
        InputEvent::Ended(_) => "ended".into(),
        event => format!("{event:?}"),
    }
}

fn describe_output(event: &OutputEvent) -> String {
    match event {
        OutputEvent::Opened(_) => "opened".into(),
        OutputEvent::Missing => "missing".into(),
        OutputEvent::Closed { .. } => "closed".into(),
        event => format!("{event:?}"),
    }
}

fn connect_input(ports: &Ports, config: InputConfig) -> (InputConnection, Receiver<String>) {
    let (sender, events) = mpsc::channel();
    let connection = ports.connect_input(config, move |event| {
        // The test may be over.
        let _ = sender.send(describe(&event));
    });
    (connection, events)
}

/// Connects the input that names `to`.
fn connect_to(ports: &Ports, to: &Port) -> (InputConnection, Receiver<String>) {
    connect_input(ports, InputConfig::port(to.identity.clone()))
}

fn connect_output(ports: &Ports, to: &Port) -> (OutputConnection, Receiver<String>) {
    let (sender, events) = mpsc::channel();
    let config = OutputConfig::port(to.identity.clone());
    let connection = ports.connect_output(config, move |event| {
        // The test may be over.
        let _ = sender.send(describe_output(&event));
    });
    (connection, events)
}

#[track_caller]
fn next(events: &Receiver<String>) -> String {
    events.recv_timeout(HANG_GUARD).expect("an event comes")
}

#[track_caller]
fn assert_lost_and_missing(state: ConnectionState) {
    assert!(matches!(state, ConnectionState::Lost(None)), "{state:?}");
}

#[test]
fn a_port_that_is_not_there_at_the_start_is_missing_once() {
    let system = FaultySystem::default();
    let ports = system.open();
    system.list(&[]);
    let (keys, piano) = (keyboard(1, "Keys"), synth(2, "Piano"));
    let (input, input_events) = connect_to(&ports, &keys);
    let (output, output_events) = connect_output(&ports, &piano);
    assert_eq!(next(&input_events), "missing");
    assert_eq!(next(&output_events), "missing");
    assert_lost_and_missing(input.state());
    assert_lost_and_missing(output.state());

    // The list changes, and the wait goes on. A port of the other direction is not the one.
    system.list(&[keyboard(3, "Pads"), synth(4, "Keys"), keyboard(5, "Piano")]);
    assert_silent(&input_events);
    assert_silent(&output_events);
    assert_lost_and_missing(input.state());
    assert_lost_and_missing(output.state());
}

#[test]
fn nothing_is_missing_before_the_ports_are_listed() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (keys, pads) = (keyboard(1, "Keys"), keyboard(2, "Pads"));
    let (_there, there_events) = connect_to(&ports, &keys);
    let (_gone, gone_events) = connect_to(&ports, &pads);
    assert_silent(&gone_events);

    system.list(std::slice::from_ref(&keys));
    assert_eq!(next(&gone_events), "missing");
    assert_eq!(next(&there_events), "opened");
}

#[test]
fn each_wait_for_an_unplugged_port_says_it() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (output, events) = connect_output(&ports, &piano);
    assert_eq!(next(&events), "opened");
    for _ in 0..2 {
        system.list(&[]);
        assert_eq!(next(&events), "closed");
        assert_eq!(next(&events), "missing");
        assert_lost_and_missing(output.state());
        system.list(std::slice::from_ref(&piano));
        assert_eq!(next(&events), "opened");
    }
}

#[test]
fn a_config_that_names_a_missing_port_says_it() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = synth(1, "Piano");
    system.list(std::slice::from_ref(&piano));
    let (output, events) = connect_output(&ports, &piano);
    assert_eq!(next(&events), "opened");

    output.set_config(OutputConfig::port(synth(2, "Drums").identity));
    assert_eq!(next(&events), "closed");
    assert_eq!(next(&events), "missing");
    // From one missing port to another.
    output.set_config(OutputConfig::port(synth(3, "Strings").identity));
    assert_eq!(next(&events), "missing");
    assert_lost_and_missing(output.state());
}

#[test]
fn a_port_that_was_not_opened_is_missing_once_it_is_unplugged() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.set_busy(&keys, true);
    system.list(std::slice::from_ref(&keys));
    let (input, events) = connect_to(&ports, &keys);
    assert_eq!(next(&events), "not opened");
    system.list(&[]);
    assert_eq!(next(&events), "missing");
    assert_lost_and_missing(input.state());
}

#[test]
fn a_port_that_broke_is_missing_once_it_is_unplugged() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.list(std::slice::from_ref(&keys));
    let (input, events) = connect_to(&ports, &keys);
    assert_eq!(next(&events), "opened");
    system.break_port(&keys, &Error::ResourceBusy);
    assert_eq!(next(&events), "broke");
    system.list(&[]);
    assert_eq!(next(&events), "missing");
    assert_lost_and_missing(input.state());
}

#[test]
fn an_input_of_all_ports_never_says_it() {
    let system = FaultySystem::default();
    let ports = system.open();
    system.list(&[]);
    let (_input, events) = connect_input(&ports, InputConfig::default());
    assert_silent(&events);
    system.list(&[keyboard(1, "Keys")]);
    assert_eq!(next(&events), "opened");
    system.list(&[]);
    assert_eq!(next(&events), "closed");
    assert_silent(&events);
}

#[test]
fn a_system_that_fails_says_no_port_is_missing() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.list(std::slice::from_ref(&keys));
    let (_input, events) = connect_to(&ports, &keys);
    assert_eq!(next(&events), "opened");
    system.fail(Error::Closed);
    assert_eq!(next(&events), "broke");
    assert_eq!(next(&events), "ended");
    assert_silent(&events);
}

#[test]
fn a_config_set_as_the_port_closes_leaves_only_the_new_one_missing() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.list(std::slice::from_ref(&keys));
    let own: Arc<OnceLock<Weak<InputConnection>>> = Arc::default();
    let own_in_function = Arc::clone(&own);
    let (sender, events) = mpsc::channel();
    let pads = InputConfig::port(keyboard(2, "Pads").identity);
    let to_keys = InputConfig::port(keys.identity.clone());
    let connection = Arc::new(ports.connect_input(to_keys, move |event| {
        if matches!(event, InputEvent::Closed { .. }) {
            let connection = own_in_function.wait().upgrade().expect("it is there");
            connection.set_config(pads.clone());
        }
        let _ = sender.send(describe(&event));
    }));
    own.set(Arc::downgrade(&connection)).unwrap();
    assert_eq!(next(&events), "opened");
    system.list(&[]);
    assert_eq!(next(&events), "closed");
    assert_eq!(next(&events), "missing");
    assert_silent(&events);
}
