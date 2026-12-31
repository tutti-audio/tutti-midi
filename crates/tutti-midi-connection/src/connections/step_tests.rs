//! The steps at times that the test makes, with no thread to take them.

use std::cell::Cell;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tutti_midi_os::testing::TestSystem;
use tutti_midi_os::{Client, Error, Port, PortDirection};
use web_time::Instant;

use super::{Connections, NextStep, OutputPorts, StepState};
use crate::page_local::PageLocal;
use crate::ports::open_client;
use crate::{OutputConfig, OutputConnection, OutputEvent, Ports};

const SECOND: Duration = Duration::from_secs(1);
const NANOSECOND: Duration = Duration::from_nanos(1);

/// A system with a synthesizer, and `Ports` on it whose steps the test takes.
struct SteppedRig {
    system: TestSystem,
    ports: Ports,
    client: Arc<PageLocal<Client>>,
    connections: Arc<Connections>,
    state: StepState,
    synth: Port,
}

impl SteppedRig {
    fn new() -> Self {
        let system = TestSystem::new();
        let synth = system.plug_in("Synth", PortDirection::Output);
        let (client, connections) = open_client(system.builder()).unwrap();
        let ports = Ports::new(Arc::clone(&client), Arc::clone(&connections));
        Self {
            system,
            ports,
            client,
            connections,
            state: StepState::default(),
            synth,
        }
    }

    fn connect(&self) -> (OutputConnection, Receiver<String>) {
        let (sender, events) = mpsc::channel();
        let config = OutputConfig::port(&self.synth);
        let connection = self.ports.connect_output(config, move |event| {
            let event = match event {
                OutputEvent::Opened(_) => "opened".to_owned(),
                event => format!("{event:?}"),
            };
            // The test may be over.
            let _ = sender.send(event);
        });
        (connection, events)
    }

    fn step_at(&mut self, now: Instant) -> NextStep {
        let step = |client: &Client| self.connections.step(client, &mut self.state, || now);
        self.client.with(step).expect("this thread opened it")
    }

    /// Takes each step when the one before it said, `count` times, and returns how many seconds
    /// after the one before each was.
    fn waits(&mut self, now: &mut Instant, count: usize) -> Vec<u64> {
        let waits = (0..count).map(|_| {
            let NextStep::At(next) = self.step_at(*now) else {
                panic!("a port waits to be tried");
            };
            let wait = next - *now;
            *now = next;
            assert_eq!(wait.subsec_nanos(), 0, "{wait:?}");
            wait.as_secs()
        });
        waits.collect()
    }
}

impl Drop for SteppedRig {
    fn drop(&mut self) {
        // There is no thread that the drop of `Ports` could wait for.
        self.connections.mark_thread_ended();
    }
}

#[test]
fn nothing_is_due_once_the_ports_are_open() {
    let mut rig = SteppedRig::new();
    let (_connection, events) = rig.connect();
    assert_eq!(rig.system.open_count(&rig.synth), 0);
    assert_eq!(rig.step_at(Instant::now()), NextStep::WhenWoken);
    assert_eq!(events.try_iter().collect::<Vec<_>>(), ["opened"]);
}

/// The time that a step asks for is read after the list of ports, so a device that goes then is
/// closed while the list that the step follows still has it.
#[test]
fn a_device_that_goes_during_a_step_is_missing_once_its_port_is_closed() {
    let mut rig = SteppedRig::new();
    let (state_sender, states) = mpsc::channel();
    let connection = Arc::new(OnceLock::<OutputConnection>::new());
    let read = Arc::clone(&connection);
    let config = OutputConfig::port(&rig.synth);
    let connected = rig.ports.connect_output(config, move |event| {
        let state = read.get().expect("set before the first step").state();
        let event = match event {
            OutputEvent::Opened(_) => "Opened",
            OutputEvent::Closed { .. } => "Closed",
            OutputEvent::Missing => "Missing",
            _ => "another",
        };
        // The test may be over.
        let _ = state_sender.send(format!("{event}, {state:?}"));
    });
    connection.set(connected).unwrap();
    let start = Instant::now();
    rig.step_at(start);
    assert_eq!(states.try_iter().collect::<Vec<_>>(), ["Opened, Running"]);

    let is_unplugged = Cell::new(false);
    let unplug_and_read_time = || {
        if !is_unplugged.replace(true) {
            rig.system.unplug(&rig.synth);
        }
        start
    };
    let step = |client: &Client| {
        rig.connections
            .step(client, &mut rig.state, unplug_and_read_time)
    };
    assert_eq!(rig.client.with(step), Some(NextStep::At(start)));
    rig.step_at(start);
    assert_eq!(
        states.try_iter().collect::<Vec<_>>(),
        ["Closed, Lost(None)", "Missing, Lost(None)"]
    );
}

/// The published ports are read after the client was found to work. A failure in between takes
/// them off their list, but they will not come back, so they are not told as missing.
#[test]
fn no_port_is_missing_when_the_system_fails_before_the_ports_are_looked_at() {
    let mut rig = SteppedRig::new();
    let (_connection, events) = rig.connect();
    let now = Instant::now();
    rig.step_at(now);
    assert_eq!(events.try_iter().collect::<Vec<_>>(), ["opened"]);

    rig.system.fail(Error::Unsupported("the system broke"));
    let clock = rig.connections.clock();
    // A list without the port, as that of the published ones is after a failure.
    let update = |client: &Client| {
        rig.connections
            .update_ports::<OutputPorts>(client, Vec::new(), true, clock, &|| now)
    };
    let next_look = rig.client.with(update);
    assert_eq!(events.try_iter().collect::<Vec<_>>(), [""; 0]);
    assert_eq!(next_look, Some(Some(now)));
    rig.step_at(now);
    let told: Vec<_> = events.try_iter().collect();
    assert!(!told.iter().any(|event| event == "Missing"), "{told:?}");
    let ended = r#"Ended(Unsupported("the system broke"))"#;
    assert_eq!(told.last().map(String::as_str), Some(ended), "{told:?}");
}

#[test]
fn a_port_that_does_not_open_is_tried_again_no_earlier_than_said() {
    let mut rig = SteppedRig::new();
    rig.system.refuse_to_open(&rig.synth, Error::ResourceBusy);
    let (_connection, events) = rig.connect();
    let start = Instant::now();
    assert_eq!(rig.step_at(start), NextStep::At(start + SECOND));
    assert_eq!(events.try_iter().count(), 1, "not opened");
    rig.system.refuse_to_open(&rig.synth, None);
    let early = start + SECOND - NANOSECOND;
    assert_eq!(rig.step_at(early), NextStep::At(start + SECOND));
    assert_eq!(rig.system.open_count(&rig.synth), 0);
    assert_eq!(rig.step_at(start + SECOND), NextStep::WhenWoken);
    assert_eq!(events.try_iter().collect::<Vec<_>>(), ["opened"]);
}

#[test]
fn the_waits_grow_to_eight_seconds_and_begin_anew_after_reopen() {
    let mut rig = SteppedRig::new();
    rig.system.refuse_to_open(&rig.synth, Error::ResourceBusy);
    let (connection, _events) = rig.connect();
    let mut now = Instant::now();
    assert_eq!(rig.waits(&mut now, 5), [1, 2, 4, 8, 8]);
    connection.reopen();
    assert_eq!(rig.waits(&mut now, 3), [1, 2, 4]);
}

#[test]
fn a_port_that_has_worked_for_more_than_eight_seconds_begins_with_short_waits() {
    for (worked_for, wait) in [(8 * SECOND, 2 * SECOND), (8 * SECOND + NANOSECOND, SECOND)] {
        let mut rig = SteppedRig::new();
        rig.system.refuse_to_open(&rig.synth, Error::ResourceBusy);
        let _connection = rig.connect();
        let start = Instant::now();
        rig.step_at(start);
        rig.system.refuse_to_open(&rig.synth, None);
        let opened_at = start + SECOND;
        rig.step_at(opened_at);
        assert_eq!(rig.system.open_count(&rig.synth), 1);
        rig.system.fail_output(&rig.synth, Error::PermissionDenied);
        let failed_at = opened_at + worked_for;
        let next = rig.step_at(failed_at);
        assert_eq!(next, NextStep::At(failed_at + wait), "{worked_for:?}");
    }
}
