//! The latency offset of a connection.
//!
//! The times are far ahead, so that none has passed, and each is compared with another that was
//! given for the same reading of the clock.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::tutti_units::Seconds;
use tutti_midi_connection::tutti_midi_os::{Port, PortDirection};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{
    ConnectionState, InputConfig, InputConnection, InputEvent, OutputConfig, OutputConnection,
    OutputEvent, Ports,
};

use crate::system::{FaultySystem, keyboard, port};
use crate::{HANG_GUARD, assert_silent, note, note_end, wait_for_outputs_to_apply, wait_until};

const SECOND: Duration = Duration::from_secs(1);

fn synth(number: u64) -> Port {
    port(number, &format!("Synth {number}"), PortDirection::Output)
}

fn output_config(to: &Port, offset: f64) -> OutputConfig {
    let mut config = OutputConfig::port(to);
    config.latency_offset = Seconds::new(offset);
    config
}

fn input_config(offset: f64) -> InputConfig {
    let mut config = InputConfig::default();
    config.latency_offset = Seconds::new(offset);
    config
}

fn connect_output(ports: &Ports, config: OutputConfig) -> (OutputConnection, Receiver<String>) {
    let (sender, events) = mpsc::channel();
    let connection = ports.connect_output(config, move |event: OutputEvent| {
        // The test may be over.
        let _ = sender.send(format!("{event:?}"));
    });
    wait_until(|| connection.open_port().is_some());
    events.recv_timeout(HANG_GUARD).expect("it is opened");
    (connection, events)
}

/// Returns how long after the first packet each packet of the ports is for, in microseconds.
fn times_after_first(system: &FaultySystem, ports: &[&Port]) -> Vec<i128> {
    let sent = ports.iter().flat_map(|port| system.sent_times(port));
    let micros: Vec<_> = sent.map(|(at, _)| i128::from(at.as_micros())).collect();
    micros.iter().map(|at| at - micros[0]).collect()
}

#[test]
fn the_offset_is_added_to_the_time_of_what_is_sent() {
    let system = FaultySystem::default();
    let ports = system.open();
    let synths = [synth(1), synth(2), synth(3)];
    system.list(&synths);
    let offsets = [0.0, 0.25, -0.5];
    let outputs: Vec<_> = synths
        .iter()
        .zip(offsets)
        .map(|(to, offset)| connect_output(&ports, output_config(to, offset)))
        .collect();
    let at = Instant::now() + 60 * SECOND;
    for (output, _) in &outputs {
        output.send_at(at, &[note()]).unwrap();
    }
    let times = times_after_first(&system, &[&synths[0], &synths[1], &synths[2]]);
    assert_eq!(times, [0, 250_000, -500_000]);
}

#[test]
fn a_change_of_the_offset_alone_keeps_the_port_and_its_notes() {
    let system = FaultySystem::default();
    let ports = system.open();
    let to = synth(1);
    system.list(std::slice::from_ref(&to));
    let (output, events) = connect_output(&ports, output_config(&to, 0.0));
    let now = Instant::now();
    output.send_at(now, &[note()]).unwrap();
    output.set_config(output_config(&to, -0.5));
    // Also before the config is applied.
    output.send_at(now, &[note()]).unwrap();
    wait_for_outputs_to_apply(&ports);
    assert_silent(&events);
    assert_eq!(system.count_opened_outputs(), 1);
    assert_eq!(system.delivered(&to), [note(), note()]);
    output.release();
    assert_eq!(
        system.delivered(&to),
        [note(), note(), note_end(), note_end()]
    );
}

#[test]
fn only_a_config_that_asks_for_another_port_is_opening() {
    let system = FaultySystem::default();
    let ports = system.open();
    let to = synth(1);
    system.list(std::slice::from_ref(&to));
    let subject: Arc<OnceLock<OutputConnection>> = Arc::default();
    let (sender, states) = mpsc::channel();
    let in_function = Arc::clone(&subject);
    let port = to.clone();
    // The thread of `Ports` applies configs, so while it is in this function it applies none.
    let output = ports.connect_output(output_config(&to, 0.0), move |event| {
        if matches!(event, OutputEvent::Opened(_)) {
            let output = in_function.wait();
            output.set_config(output_config(&port, 0.5));
            let same_port = output.state();
            output.set_config(output_config(&synth(2), 0.5));
            // The test may be over.
            let _ = sender.send((same_port, output.state()));
        }
    });
    subject.set(output).unwrap();
    let (same_port, other_port) = states.recv_timeout(HANG_GUARD).expect("it is opened");
    assert!(
        matches!(same_port, ConnectionState::Running),
        "{same_port:?}"
    );
    assert!(
        matches!(other_port, ConnectionState::Opening),
        "{other_port:?}"
    );
}

#[test]
fn what_is_sent_after_the_offset_is_lowered_does_not_pass_what_was_sent_before() {
    let system = FaultySystem::default();
    let ports = system.open();
    let to = synth(1);
    system.list(std::slice::from_ref(&to));
    let (output, _events) = connect_output(&ports, output_config(&to, 2.0));
    let at = Instant::now() + 60 * SECOND;
    output.send_at(at, &[note()]).unwrap();
    output.set_config(output_config(&to, 0.0));
    // Two seconds earlier by its offset, so it goes with the one before.
    output.send_at(at, &[note_end()]).unwrap();
    // One that is later than that goes at its own time.
    output.send_at(at + 5 * SECOND, &[note()]).unwrap();
    assert_eq!(times_after_first(&system, &[&to]), [0, 0, 3_000_000]);
}

#[test]
fn without_a_change_of_the_offset_the_app_orders_its_own_times() {
    let system = FaultySystem::default();
    let ports = system.open();
    let to = synth(1);
    system.list(std::slice::from_ref(&to));
    let (output, _events) = connect_output(&ports, output_config(&to, 2.0));
    let at = Instant::now() + 60 * SECOND;
    output.send_at(at + SECOND, &[note()]).unwrap();
    output.send_at(at, &[note()]).unwrap();
    assert_eq!(times_after_first(&system, &[&to]), [0, -1_000_000]);
}

#[test]
fn an_offset_that_is_not_finite_counts_as_zero() {
    let system = FaultySystem::default();
    let ports = system.open();
    let synths = [synth(1), synth(2)];
    system.list(&synths);
    let (plain, _events) = connect_output(&ports, output_config(&synths[0], 0.0));
    let (other, events) = connect_output(&ports, output_config(&synths[1], f64::NAN));
    assert_eq!(other.config().latency_offset, Seconds::ZERO);
    other.set_config(output_config(&synths[1], f64::INFINITY));
    assert_eq!(other.config().latency_offset, Seconds::ZERO);
    wait_for_outputs_to_apply(&ports);
    assert_silent(&events);
    let at = Instant::now() + 60 * SECOND;
    plain.send_at(at, &[note()]).unwrap();
    other.send_at(at, &[note()]).unwrap();
    assert_eq!(
        times_after_first(&system, &[&synths[0], &synths[1]]),
        [0, 0]
    );
}

fn connect_input(ports: &Ports, offset: f64) -> (InputConnection, Receiver<Instant>) {
    let (sender, times) = mpsc::channel();
    let connection = ports.connect_input(input_config(offset), move |event| {
        if let InputEvent::Received { at, .. } = event {
            // The test may be over.
            let _ = sender.send(at);
        }
    });
    wait_until(|| !connection.open_ports().is_empty());
    (connection, times)
}

#[test]
fn the_offset_is_taken_from_the_time_of_what_arrives() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.list(std::slice::from_ref(&keys));
    let (_plain, plain) = connect_input(&ports, 0.0);
    let (_late, late) = connect_input(&ports, 0.25);
    let (changed, early) = connect_input(&ports, 0.0);
    changed.set_config(input_config(-0.5));
    system.play(&keys, note());
    let at = plain.recv_timeout(HANG_GUARD).expect("it arrives");
    let late = late.recv_timeout(HANG_GUARD).expect("it arrives");
    let early = early.recv_timeout(HANG_GUARD).expect("it arrives");
    assert_eq!(at - late, SECOND / 4);
    assert_eq!(early - at, SECOND / 2);
    assert_eq!(system.count_opened(), 1);
}

#[cfg(feature = "serde")]
#[test]
fn a_saved_offset_that_is_not_finite_is_refused() {
    use serde::Deserialize;
    use serde::de::value::{Error, MapDeserializer};

    let read = |offset: f64| {
        let fields = [("latency_offset", offset)].into_iter();
        InputConfig::deserialize(MapDeserializer::<_, Error>::new(fields))
    };
    assert_eq!(read(0.25).unwrap(), input_config(0.25));
    assert!(read(f64::NAN).is_err());
    assert!(read(f64::INFINITY).is_err());
}
