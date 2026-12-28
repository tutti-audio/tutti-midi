//! A connection that is given another config.

use std::sync::mpsc::{self, Receiver, TrySendError};
use std::sync::{Arc, OnceLock, Weak};

use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
use tutti_midi_connection::tutti_midi_os::{Port, PortDirection};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{
    InputConfig, InputConnection, InputEvent, OutputConfig, OutputConnection, OutputEvent, Ports,
};

use crate::system::{FaultySystem, keyboard, port};
use crate::{HANG_GUARD, assert_silent, note, note_end, other_note, wait_until};

fn synth(id: u64, name: &str) -> Port {
    port(id, name, PortDirection::Output)
}

/// An output event in a few words.
fn describe(event: &OutputEvent) -> String {
    match event {
        OutputEvent::Opened(port) => format!("{} opened", port.name),
        OutputEvent::Closed {
            port, error: None, ..
        } => format!("{} closed", port.name),
        OutputEvent::Missing => "missing".into(),
        event => format!("{event:?}"),
    }
}

/// An input event in a few words.
fn describe_input(event: &InputEvent) -> String {
    match event {
        InputEvent::Opened(port) => format!("{} opened", port.name),
        InputEvent::Closed {
            port, error: None, ..
        } => format!("{} closed", port.name),
        InputEvent::Received { packet, .. } => format!("{packet:?}"),
        event => format!("{event:?}"),
    }
}

#[track_caller]
fn next(events: &Receiver<String>) -> String {
    events.recv_timeout(HANG_GUARD).expect("an event comes")
}

fn connect_output(ports: &Ports, to: &Port) -> (OutputConnection, Receiver<String>) {
    let (sender, events) = mpsc::channel();
    let config = OutputConfig::port(to.identity.clone());
    let connection = ports.connect_output(config, move |event| {
        // The test may be over.
        let _ = sender.send(describe(&event));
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

/// Two synthesizers, and an open connection to the first.
struct Rig {
    system: FaultySystem,
    _ports: Ports,
    piano: Port,
    drums: Port,
    connection: OutputConnection,
    events: Receiver<String>,
}

impl Rig {
    fn new() -> Self {
        let system = FaultySystem::default();
        let ports = system.open();
        let (piano, drums) = (synth(1, "Piano"), synth(2, "Drums"));
        system.list(&[piano.clone(), drums.clone()]);
        let (connection, events) = connect_output(&ports, &piano);
        assert_eq!(next(&events), "Piano opened");
        Self {
            system,
            _ports: ports,
            piano,
            drums,
            connection,
            events,
        }
    }

    #[track_caller]
    fn send(&self, packet: Ump) {
        self.connection.send_at(Instant::now(), &[packet]).unwrap();
    }

    #[track_caller]
    fn choose(&self, port: &Port) {
        let config = OutputConfig::port(port.identity.clone());
        self.connection.set_config(config.clone());
        assert_eq!(self.connection.config(), config);
    }
}

#[test]
fn the_same_config_again_changes_nothing_and_the_note_goes_on() {
    let rig = Rig::new();
    rig.send(note());
    rig.choose(&rig.piano);
    assert_silent(&rig.events);
    assert_eq!(rig.system.delivered(&rig.piano), [note()]);
    assert_eq!(rig.system.count_opened_outputs(), 1);
    // It is still known to be on.
    rig.connection.release();
    assert_eq!(rig.system.delivered(&rig.piano), [note(), note_end()]);
}

#[test]
fn another_port_leaves_the_old_one_with_its_notes_ended() {
    let rig = Rig::new();
    rig.send(note());
    rig.choose(&rig.drums);
    assert_eq!(next(&rig.events), "Piano closed");
    assert_eq!(next(&rig.events), "Drums opened");
    wait_until(|| rig.system.count_open_outputs(&rig.piano) == 0);
    rig.send(other_note());
    assert_eq!(rig.system.delivered(&rig.piano), [note(), note_end()]);
    assert_eq!(rig.system.delivered(&rig.drums), [other_note()]);
}

#[test]
fn nothing_goes_to_the_old_port_while_the_new_one_is_not_there() {
    let rig = Rig::new();
    rig.send(note());
    rig.choose(&synth(3, "Strings"));
    let result = rig.connection.send_at(Instant::now(), &[other_note()]);
    assert!(
        matches!(result, Err(TrySendError::Disconnected(_))),
        "{result:?}"
    );
    assert_eq!(next(&rig.events), "Piano closed");
    assert_eq!(next(&rig.events), "missing");
    assert_eq!(rig.system.delivered(&rig.piano), [note(), note_end()]);
}

#[test]
fn ends_that_the_old_port_refuses_are_offered_to_that_port_only() {
    let rig = Rig::new();
    rig.send(note());
    rig.system.set_refusing_note_offs(&rig.piano, true);
    rig.choose(&rig.drums);
    assert_eq!(next(&rig.events), "Piano closed");
    assert_eq!(next(&rig.events), "Drums opened");
    // They do not stand in the way of the new port.
    rig.send(other_note());
    assert_eq!(rig.system.delivered(&rig.drums), [other_note()]);

    rig.system.set_refusing_note_offs(&rig.piano, false);
    wait_until(|| rig.system.count_open_outputs(&rig.piano) == 0);
    assert_eq!(rig.system.delivered(&rig.piano), [note(), note_end()]);
    assert_eq!(rig.system.delivered(&rig.drums), [other_note()]);
    assert_eq!(rig.connection.losses().total(), 0);
}

#[test]
fn ends_that_the_old_port_goes_on_refusing_are_counted() {
    let rig = Rig::new();
    rig.send(note());
    rig.system.set_refusing_note_offs(&rig.piano, true);
    rig.choose(&rig.drums);
    wait_until(|| rig.system.count_open_outputs(&rig.piano) == 0);
    assert_eq!(rig.system.delivered(&rig.piano), [note()]);
    wait_until(|| rig.connection.losses().total() == 1);
}

#[test]
fn ends_for_a_port_that_is_left_while_it_is_gone_are_given_up() {
    let rig = Rig::new();
    rig.send(note());
    rig.system.list(std::slice::from_ref(&rig.drums));
    assert_eq!(next(&rig.events), "Piano closed");
    assert_eq!(next(&rig.events), "missing");
    rig.choose(&rig.drums);
    assert_eq!(next(&rig.events), "Drums opened");
    assert_eq!(rig.connection.losses().total(), 1);

    let piano = synth(3, "Piano");
    rig.system.list(&[piano.clone(), rig.drums.clone()]);
    rig.choose(&piano);
    assert_eq!(next(&rig.events), "Drums closed");
    assert_eq!(next(&rig.events), "Piano opened");
    assert!(rig.system.delivered(&piano).is_empty());
    assert!(rig.system.delivered(&rig.drums).is_empty());
}

#[test]
fn a_function_of_an_output_can_set_its_own_config() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (piano, drums) = (synth(1, "Piano"), synth(2, "Drums"));
    let own: Arc<OnceLock<Weak<OutputConnection>>> = Arc::default();
    let own_in_function = Arc::clone(&own);
    let (sender, events) = mpsc::channel();
    let [to_piano, to_drums] =
        [&piano, &drums].map(|port| OutputConfig::port(port.identity.clone()));
    let connection = Arc::new(ports.connect_output(to_piano, move |event| {
        let connection = own_in_function.wait().upgrade().expect("it is there");
        let mut said = describe(&event);
        if said == "Piano opened" {
            connection.set_config(to_drums.clone());
            assert_eq!(connection.config(), to_drums);
            // It is set and not applied, so nothing goes anywhere.
            let result = connection.send_at(Instant::now(), &[note()]);
            said = format!("{said}, sent: {}", result.is_ok());
        }
        let _ = sender.send(said);
    }));
    own.set(Arc::downgrade(&connection)).unwrap();

    system.list(&[piano.clone(), drums]);
    assert_eq!(next(&events), "Piano opened, sent: false");
    assert_eq!(next(&events), "Piano closed");
    assert_eq!(next(&events), "Drums opened");
    assert!(system.delivered(&piano).is_empty());
}

#[test]
fn a_function_of_an_input_can_set_its_own_config_as_packets_arrive() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (keys, pads) = (keyboard(1, "Keys"), keyboard(2, "Pads"));
    system.list(&[keys.clone(), pads.clone()]);
    let own: Arc<OnceLock<Weak<InputConnection>>> = Arc::default();
    let own_in_function = Arc::clone(&own);
    let (sender, events) = mpsc::channel();
    let [to_keys, to_pads] = [&keys, &pads].map(|port| InputConfig::port(port.identity.clone()));
    let connection = Arc::new(ports.connect_input(to_keys, move |event| {
        if matches!(event, InputEvent::Received { .. }) {
            let connection = own_in_function.wait().upgrade().expect("it is there");
            connection.set_config(to_pads.clone());
            assert_eq!(connection.config(), to_pads);
        }
        let _ = sender.send(describe_input(&event));
    }));
    own.set(Arc::downgrade(&connection)).unwrap();
    assert_eq!(next(&events), "Keys opened");

    // On a thread of its own, so that a function that waits for itself fails the test.
    let playing = std::thread::spawn({
        let (system, keys) = (system.clone(), keys.clone());
        move || system.play(&keys, note())
    });
    assert_eq!(next(&events), format!("{:?}", note()));
    assert_eq!(next(&events), "Keys closed");
    assert_eq!(next(&events), "Pads opened");
    playing.join().unwrap();
}

#[test]
fn one_of_two_inputs_can_leave_their_port() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (keys, pads) = (keyboard(1, "Keys"), keyboard(2, "Pads"));
    system.list(&[keys.clone(), pads.clone()]);
    let to_keys = InputConfig::port(keys.identity.clone());
    let (leaving, leaving_events) = connect_input(&ports, to_keys.clone());
    let (_staying, staying_events) = connect_input(&ports, to_keys);
    assert_eq!(next(&leaving_events), "Keys opened");
    assert_eq!(next(&staying_events), "Keys opened");

    leaving.set_config(InputConfig::port(pads.identity.clone()));
    assert_eq!(next(&leaving_events), "Keys closed");
    assert_eq!(next(&leaving_events), "Pads opened");
    system.play(&keys, note());
    assert_eq!(next(&staying_events), format!("{:?}", note()));
    assert_silent(&leaving_events);
    assert_eq!(system.count_open(&keys), 1);
}

#[test]
fn a_port_that_stays_says_nothing_as_the_others_come_and_go() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (keys, pads) = (keyboard(1, "Keys"), keyboard(2, "Pads"));
    system.list(std::slice::from_ref(&keys));
    let (connection, events) = connect_input(&ports, InputConfig::default());
    assert_eq!(next(&events), "Keys opened");
    system.list(&[keys.clone(), pads.clone()]);
    assert_eq!(next(&events), "Pads opened");

    connection.set_config(InputConfig::port(keys.identity.clone()));
    assert_eq!(next(&events), "Pads closed");
    wait_until(|| system.count_open(&pads) == 0);
    system.play(&keys, note());
    assert_eq!(next(&events), format!("{:?}", note()));

    connection.set_config(InputConfig::default());
    assert_eq!(next(&events), "Pads opened");
    system.play(&keys, note_end());
    assert_eq!(next(&events), format!("{:?}", note_end()));
    // The keyboard was opened once for all of this.
    assert_eq!(system.count_opened(), 3);
}
