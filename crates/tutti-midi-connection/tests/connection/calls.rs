//! Where the functions of connections are called from.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, ThreadId};

use tutti_midi_connection::tutti_midi_os::PortDirection;
use tutti_midi_connection::{InputConfig, OutputConfig, OutputConnection, Ports};

use crate::system::{FaultySystem, keyboard, port};
use crate::{HANG_GUARD, wait_for_outputs_to_apply};

/// Connects an output whose function says which thread each of its calls is on.
fn connect(ports: &Ports, config: OutputConfig, calls: &Sender<ThreadId>) -> OutputConnection {
    let calls = calls.clone();
    ports.connect_output(config, move |_| {
        // The test may be over.
        let _ = calls.send(thread::current().id());
    })
}

#[track_caller]
fn next(calls: &Receiver<ThreadId>) -> ThreadId {
    calls.recv_timeout(HANG_GUARD).expect("an event comes")
}

#[test]
fn no_function_is_called_from_inside_a_call_of_the_app() {
    let system = FaultySystem::default();
    let ports = system.open();
    let synth = port(1, "Piano", PortDirection::Output);
    let other = port(2, "Organ", PortDirection::Output);
    let keys = keyboard(3, "Keys");
    system.list(&[synth.clone(), other.clone(), keys]);
    let (calls, called) = mpsc::channel();

    let first = connect(&ports, OutputConfig::port(&synth), &calls);
    let mut threads = vec![next(&called)];
    // Its port is open already, so there is something to say at once.
    let second = connect(&ports, OutputConfig::port(&synth), &calls);
    threads.push(next(&called));
    let input_calls = calls.clone();
    let input = ports.connect_input(InputConfig::default(), move |_| {
        let _ = input_calls.send(thread::current().id());
    });
    threads.push(next(&called));
    first.set_config(OutputConfig::port(&other));
    threads.extend([next(&called), next(&called)]);
    first.reopen();
    threads.extend([next(&called), next(&called)]);
    drop((first, second, input));
    wait_for_outputs_to_apply(&ports);

    threads.extend(called.try_iter());
    let this_thread = thread::current().id();
    assert!(!threads.contains(&this_thread), "{threads:?}");
}
