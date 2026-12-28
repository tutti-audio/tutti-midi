//! What `state()` says.

use std::sync::mpsc::{self, Receiver};

use tutti_midi_connection::tutti_midi_os::{Error, PortDirection};
use tutti_midi_connection::{
    ConnectionState, InputConfig, InputConnection, InputEvent, OutputConfig, OutputConnection,
    OutputEvent, Ports,
};

use crate::system::{FaultySystem, keyboard, port};
use crate::{HANG_GUARD, assert_silent, wait_until};

/// Connects an input, and returns a channel that says when its function was called.
fn connect_input(ports: &Ports, config: InputConfig) -> (InputConnection, Receiver<InputEvent>) {
    let (sender, events) = mpsc::channel();
    let connection = ports.connect_input(config, move |event| {
        // The test may be over.
        let _ = sender.send(event);
    });
    (connection, events)
}

fn connect_output(
    ports: &Ports,
    config: OutputConfig,
) -> (OutputConnection, Receiver<OutputEvent>) {
    let (sender, events) = mpsc::channel();
    let connection = ports.connect_output(config, move |event| {
        // The test may be over.
        let _ = sender.send(event);
    });
    (connection, events)
}

#[track_caller]
fn next<E>(events: &Receiver<E>) -> E {
    events.recv_timeout(HANG_GUARD).expect("an event comes")
}

#[test]
fn a_connection_is_opening_until_the_ports_are_listed() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    let (input, _events) = connect_input(&ports, InputConfig::port(keys.identity.clone()));
    let (all, _all_events) = connect_input(&ports, InputConfig::default());
    for state in [input.state(), all.state()] {
        assert!(matches!(state, ConnectionState::Opening), "{state:?}");
    }
}

#[test]
fn a_missing_port_is_lost_until_it_is_plugged_in() {
    let system = FaultySystem::default();
    let ports = system.open();
    system.list(&[]);
    ports.ready().recv_timeout(HANG_GUARD).unwrap();
    let synth = port(1, "Synth", PortDirection::Output);
    let (output, events) = connect_output(&ports, OutputConfig::port(synth.identity.clone()));
    assert!(matches!(next(&events), OutputEvent::Missing));
    let state = output.state();
    assert!(matches!(state, ConnectionState::Lost(None)), "{state:?}");
    let (all, _all_events) = connect_input(&ports, InputConfig::default());
    // It says nothing, as there is nothing to say.
    wait_until(|| matches!(all.state(), ConnectionState::Running));

    system.list(std::slice::from_ref(&synth));
    assert!(matches!(next(&events), OutputEvent::Opened(_)));
    let state = output.state();
    assert!(matches!(state, ConnectionState::Running), "{state:?}");

    system.list(&[]);
    assert!(matches!(next(&events), OutputEvent::Closed { .. }));
    assert!(matches!(next(&events), OutputEvent::Missing));
    let state = output.state();
    assert!(matches!(state, ConnectionState::Lost(None)), "{state:?}");
}

#[test]
fn a_port_that_cannot_be_opened_is_lost_for_that_reason() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.set_busy(&keys, true);
    system.list(std::slice::from_ref(&keys));
    let (input, events) = connect_input(&ports, InputConfig::port(keys.identity.clone()));
    assert!(matches!(next(&events), InputEvent::NotOpened { .. }));
    let state = input.state();
    assert!(
        matches!(state, ConnectionState::Lost(Some(Error::ResourceBusy))),
        "{state:?}"
    );
}

#[test]
fn a_port_that_stops_working_is_lost_for_that_reason() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.list(std::slice::from_ref(&keys));
    let (input, events) = connect_input(&ports, InputConfig::default());
    assert!(matches!(next(&events), InputEvent::Opened(_)));
    system.break_port(&keys, &Error::ResourceBusy);
    assert!(matches!(next(&events), InputEvent::Closed { .. }));
    let state = input.state();
    assert!(
        matches!(state, ConnectionState::Lost(Some(Error::ResourceBusy))),
        "{state:?}"
    );
    // It is tried again, and works.
    assert!(matches!(next(&events), InputEvent::Opened(_)));
    let state = input.state();
    assert!(matches!(state, ConnectionState::Running), "{state:?}");
}

#[test]
fn a_config_that_is_set_and_not_applied_is_opening() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    let synth = port(2, "Synth", PortDirection::Output);
    system.list(&[keys.clone(), synth.clone()]);
    let (input, events) = connect_input(&ports, InputConfig::default());
    assert!(matches!(next(&events), InputEvent::Opened(_)));
    let state = input.state();
    assert!(matches!(state, ConnectionState::Running), "{state:?}");

    // The thread of `Ports` applies configs, so while it is in this function it applies none.
    let (opened, openings) = mpsc::channel();
    let (go_on, gate) = mpsc::channel::<()>();
    let config = OutputConfig::port(synth.identity.clone());
    let _output = ports.connect_output(config, move |_| {
        let _ = opened.send(());
        let _ = gate.recv_timeout(HANG_GUARD);
    });
    next(&openings);
    let absent = keyboard(3, "Pads");
    input.set_config(InputConfig::port(absent.identity.clone()));
    let state = input.state();
    assert!(matches!(state, ConnectionState::Opening), "{state:?}");

    go_on.send(()).unwrap();
    assert!(matches!(next(&events), InputEvent::Closed { .. }));
    assert!(matches!(next(&events), InputEvent::Missing));
    let state = input.state();
    assert!(matches!(state, ConnectionState::Lost(None)), "{state:?}");
}

#[test]
fn a_system_that_fails_ends_the_state() {
    let system = FaultySystem::default();
    let ports = system.open();
    system.list(&[]);
    let (input, events) = connect_input(&ports, InputConfig::default());
    system.fail(Error::Closed);
    assert!(matches!(next(&events), InputEvent::Ended(_)));
    let state = input.state();
    assert!(
        matches!(state, ConnectionState::Ended(Error::Closed)),
        "{state:?}"
    );
}

#[test]
fn a_function_that_panics_ends_the_state() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.list(std::slice::from_ref(&keys));
    let (sender, called) = mpsc::channel();
    let input = ports.connect_input(InputConfig::default(), move |_| {
        let _ = sender.send(());
        panic!("as the test asks");
    });
    next(&called);
    wait_until(|| input.error().is_some());
    let state = input.state();
    assert!(
        matches!(state, ConnectionState::Ended(Error::Panicked)),
        "{state:?}"
    );
}

#[test]
fn an_input_of_all_ports_follows_a_change_that_has_no_event() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.set_busy(&keys, true);
    system.list(std::slice::from_ref(&keys));
    let (input, events) = connect_input(&ports, InputConfig::default());
    assert!(matches!(next(&events), InputEvent::NotOpened { .. }));
    let state = input.state();
    assert!(matches!(state, ConnectionState::Lost(Some(_))), "{state:?}");
    system.list(&[]);
    wait_until(|| matches!(input.state(), ConnectionState::Running));
    assert!(input.ports_not_opened().is_empty());
    assert_silent(&events);
}
