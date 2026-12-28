//! The steps at times that the test makes, with no thread to take them.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use tutti_midi_os::testing::TestSystem;
use tutti_midi_os::{Client, Error, Port, PortDirection};
use web_time::Instant;

use super::{Connections, NextStep, StepState};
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
