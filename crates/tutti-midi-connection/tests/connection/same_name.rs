//! A port that has come back under another identity, found by the name that was saved.

use std::sync::mpsc::{self, Receiver};

use tutti_midi_connection::tutti_midi_os::{
    OsPortIdentity, Port, PortDirection, PortId, PortMatch, SavedPort,
};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{
    ConnectionState, InputConfig, InputConnection, InputEvent, OutputConfig, OutputConnection,
    OutputEvent, Ports,
};

use crate::system::FaultySystem;
use crate::{
    HANG_GUARD, assert_silent, note, note_end, other_note, wait_for_outputs_to_apply, wait_until,
};

/// A port named "Keys", with an identity of its own.
fn keys(number: u64, direction: PortDirection) -> Port {
    let identity = OsPortIdentity::Other(format!("socket {number}"));
    Port::new(PortId::from(number), identity, "Keys", direction)
}

fn synth(number: u64) -> Port {
    keys(number, PortDirection::Output)
}

fn keyboard(number: u64) -> Port {
    keys(number, PortDirection::Input)
}

fn output_config(saved: &Port, accepts_same_name: bool) -> OutputConfig {
    let mut config = OutputConfig::port(saved);
    config.accepts_same_name = accepts_same_name;
    config
}

fn input_config(saved: &Port, accepts_same_name: bool) -> InputConfig {
    let mut config = InputConfig::port(saved);
    config.accepts_same_name = accepts_same_name;
    config
}

/// An event in a word, with the socket of its port.
fn describe_output(event: &OutputEvent) -> String {
    match event {
        OutputEvent::Opened(port) => format!("opened {}", port.identity),
        OutputEvent::Closed {
            port, error: None, ..
        } => format!("closed {}", port.identity),
        OutputEvent::Missing => "missing".into(),
        event => format!("{event:?}"),
    }
}

fn describe_input(event: &InputEvent) -> String {
    match event {
        InputEvent::Opened(port) => format!("opened {}", port.identity),
        InputEvent::Closed {
            port, error: None, ..
        } => format!("closed {}", port.identity),
        InputEvent::Received { .. } => "received".into(),
        InputEvent::Missing => "missing".into(),
        event => format!("{event:?}"),
    }
}

fn opened(port: &Port) -> String {
    format!("opened {}", port.identity)
}

fn closed(port: &Port) -> String {
    format!("closed {}", port.identity)
}

#[track_caller]
fn next(events: &Receiver<String>) -> String {
    events.recv_timeout(HANG_GUARD).expect("an event comes")
}

fn connect_output(ports: &Ports, config: OutputConfig) -> (OutputConnection, Receiver<String>) {
    let (sender, events) = mpsc::channel();
    let connection = ports.connect_output(config, move |event| {
        // The test may be over.
        let _ = sender.send(describe_output(&event));
    });
    (connection, events)
}

fn connect_input(ports: &Ports, config: InputConfig) -> (InputConnection, Receiver<String>) {
    let (sender, events) = mpsc::channel();
    let connection = ports.connect_input(config, move |event| {
        // The test may be over.
        let _ = sender.send(describe_input(&event));
    });
    (connection, events)
}

#[track_caller]
fn assert_missing(state: ConnectionState) {
    assert!(matches!(state, ConnectionState::Lost(None)), "{state:?}");
}

#[test]
fn a_port_of_the_same_name_is_not_taken_unless_the_config_says_so() {
    let system = FaultySystem::default();
    let ports = system.open();
    system.list(&[synth(2), keyboard(3)]);
    let (output, events) = connect_output(&ports, OutputConfig::port(&synth(1)));
    assert_eq!(next(&events), "missing");
    assert_missing(output.state());
    let (input, events) = connect_input(&ports, InputConfig::port(&keyboard(1)));
    assert_eq!(next(&events), "missing");
    assert_missing(input.state());
    assert_eq!(system.count_opened(), 0);
}

#[test]
fn the_one_port_of_the_same_name_is_opened_and_the_config_is_kept() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (other_synth, other_keyboard) = (synth(2), keyboard(3));
    system.list(&[other_synth.clone(), other_keyboard.clone()]);
    let config = output_config(&synth(1), true);
    let (output, events) = connect_output(&ports, config.clone());
    assert_eq!(next(&events), opened(&other_synth));
    assert!(matches!(output.state(), ConnectionState::Running));
    assert_eq!(output.open_port(), Some(other_synth.clone()));
    assert_eq!(output.config(), config);
    output.send_at(Instant::now(), &[note()]).unwrap();
    assert_eq!(system.delivered(&other_synth), [note()]);

    let config = input_config(&keyboard(1), true);
    let (input, events) = connect_input(&ports, config.clone());
    assert_eq!(next(&events), opened(&other_keyboard));
    assert!(matches!(input.state(), ConnectionState::Running));
    assert_eq!(input.config(), config);
    system.play(&other_keyboard, note());
    assert_eq!(next(&events), "received");
}

#[test]
fn two_ports_of_the_name_are_both_left_closed() {
    let system = FaultySystem::default();
    let ports = system.open();
    let two = [synth(2), synth(3)];
    system.list(&two);
    let saved = SavedPort::from(&synth(1));
    let (output, events) = connect_output(&ports, output_config(&synth(1), true));
    assert_eq!(next(&events), "missing");
    assert_missing(output.state());
    assert_eq!(system.count_opened(), 0);
    let list = ports.list();
    let found = saved.find(&list, PortDirection::Output);
    assert_eq!(
        found,
        Some(PortMatch::Ambiguous(vec![&two[0], &two[1]])),
        "the app chooses from these"
    );
    // With one of them gone, the other is taken.
    system.list(&two[1..]);
    assert_eq!(next(&events), opened(&two[1]));
}

#[test]
fn a_port_that_is_open_stays_when_another_of_its_name_comes() {
    let system = FaultySystem::default();
    let ports = system.open();
    system.list(&[synth(2)]);
    let (output, events) = connect_output(&ports, output_config(&synth(1), true));
    assert_eq!(next(&events), opened(&synth(2)));
    output.send_at(Instant::now(), &[note()]).unwrap();
    system.list(&[synth(3), synth(2)]);
    wait_until(|| ports.list().len() == 2);
    assert_silent(&events);
    assert!(matches!(output.state(), ConnectionState::Running));
    assert_eq!(system.delivered(&synth(2)), [note()]);
}

#[test]
fn when_the_saved_port_is_back_the_other_is_left_with_its_notes_ended() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (saved, other) = (synth(1), synth(2));
    system.list(std::slice::from_ref(&other));
    let (output, events) = connect_output(&ports, output_config(&saved, true));
    assert_eq!(next(&events), opened(&other));
    output.send_at(Instant::now(), &[note()]).unwrap();
    system.list(&[other.clone(), saved.clone()]);
    assert_eq!(next(&events), closed(&other));
    assert_eq!(next(&events), opened(&saved));
    wait_until(|| system.count_open_outputs(&other) == 0);
    output.send_at(Instant::now(), &[other_note()]).unwrap();
    assert_eq!(system.delivered(&other), [note(), note_end()]);
    assert_eq!(system.delivered(&saved), [other_note()]);
}

#[test]
fn ends_that_the_other_port_refuses_are_offered_to_it_only() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (saved, other) = (synth(1), synth(2));
    system.list(std::slice::from_ref(&other));
    let (output, events) = connect_output(&ports, output_config(&saved, true));
    assert_eq!(next(&events), opened(&other));
    output.send_at(Instant::now(), &[note()]).unwrap();
    system.set_refusing_note_offs(&other, true);
    system.list(&[other.clone(), saved.clone()]);
    assert_eq!(next(&events), closed(&other));
    assert_eq!(next(&events), opened(&saved));
    system.set_refusing_note_offs(&other, false);
    wait_until(|| system.delivered(&other) == [note(), note_end()]);
    wait_until(|| system.count_open_outputs(&other) == 0);
    assert_eq!(system.delivered(&saved), []);
}

#[test]
fn an_input_goes_back_to_the_saved_port() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (saved, other) = (keyboard(1), keyboard(2));
    system.list(std::slice::from_ref(&other));
    let (_input, events) = connect_input(&ports, input_config(&saved, true));
    assert_eq!(next(&events), opened(&other));
    system.list(&[other.clone(), saved.clone()]);
    assert_eq!(next(&events), closed(&other));
    assert_eq!(next(&events), opened(&saved));
    wait_until(|| system.count_open(&other) == 0);
    system.play(&saved, note());
    assert_eq!(next(&events), "received");
}

#[test]
fn what_takes_the_same_name_can_be_changed_while_the_connection_runs() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (saved, other) = (synth(1), synth(2));
    system.list(std::slice::from_ref(&other));
    let (output, events) = connect_output(&ports, output_config(&saved, false));
    assert_eq!(next(&events), "missing");
    output.set_config(output_config(&saved, true));
    assert_eq!(next(&events), opened(&other));
    output.send_at(Instant::now(), &[note()]).unwrap();
    output.set_config(output_config(&saved, false));
    assert_eq!(next(&events), closed(&other));
    assert_eq!(next(&events), "missing");
    assert_missing(output.state());
    assert_eq!(system.delivered(&other), [note(), note_end()]);
}

#[test]
fn the_saved_port_keeps_its_notes_when_the_name_is_allowed() {
    let system = FaultySystem::default();
    let ports = system.open();
    let saved = synth(1);
    system.list(std::slice::from_ref(&saved));
    let (output, events) = connect_output(&ports, output_config(&saved, false));
    assert_eq!(next(&events), opened(&saved));
    output.send_at(Instant::now(), &[note()]).unwrap();
    output.set_config(output_config(&saved, true));
    // It goes on to the port that stays, also before the config is applied.
    output.send_at(Instant::now(), &[other_note()]).unwrap();
    wait_for_outputs_to_apply(&ports);
    assert_silent(&events);
    assert_eq!(system.delivered(&saved), [note(), other_note()]);
}

#[cfg(feature = "serde")]
#[test]
fn a_saved_config_without_the_field_takes_no_other_port() {
    for accepts_same_name in [false, true] {
        let output = output_config(&synth(1), accepts_same_name);
        let input = input_config(&keyboard(1), accepts_same_name);
        let mut saved_output = serde_json::to_value(&output).unwrap();
        let mut saved_input = serde_json::to_value(&input).unwrap();
        let read_output: OutputConfig = serde_json::from_value(saved_output.clone()).unwrap();
        let read_input: InputConfig = serde_json::from_value(saved_input.clone()).unwrap();
        assert_eq!((read_output, read_input), (output, input));
        for saved in [&mut saved_output, &mut saved_input] {
            saved.as_object_mut().unwrap().remove("accepts_same_name");
        }
        let read_output: OutputConfig = serde_json::from_value(saved_output).unwrap();
        let read_input: InputConfig = serde_json::from_value(saved_input).unwrap();
        assert!(!read_output.accepts_same_name && !read_input.accepts_same_name);
    }
}
