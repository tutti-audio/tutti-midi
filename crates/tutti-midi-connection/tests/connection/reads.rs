//! What a connection reads in the functions of connections. A read that waited for the function
//! would never answer, and the test would give up on the event.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use tutti_midi_connection::tutti_midi_os::{Error, Port, PortDirection};
use tutti_midi_connection::tutti_rt_notify::Notifiers;
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{
    ConnectionState, InputConfig, InputConnection, InputEvent, OutputConfig, OutputConnection,
    OutputEvent, Ports,
};

use crate::system::{FaultySystem, keyboard, port};
use crate::{HANG_GUARD, note, wait_until};

/// Every read of an input, in one line.
fn read_input(input: &InputConnection) -> String {
    let open: Vec<_> = input.open_ports().into_iter().map(|p| p.name).collect();
    let not_opened = input.ports_not_opened().into_iter();
    let not_opened: Vec<_> = not_opened.map(|(p, e)| (p.name, e.to_string())).collect();
    format!(
        "{:?} open={open:?} not_opened={not_opened:?} error={:?} lost={} all={}",
        input.state(),
        input.error(),
        input.losses().total(),
        input.config().port.is_none(),
    )
}

/// Every read of an output, in one line.
fn read_output(output: &OutputConnection) -> String {
    let open = output.open_port().map(|p| p.name);
    let not_opened = output.ports_not_opened().into_iter();
    let not_opened: Vec<_> = not_opened.map(|(p, e)| (p.name, e.to_string())).collect();
    format!(
        "{:?} open={open:?} not_opened={not_opened:?} error={:?} lost={} to={}",
        output.state(),
        output.error(),
        output.losses().total(),
        output.config().port,
    )
}

/// A connection that the functions of connections can read.
type Shared<C> = Arc<OnceLock<Weak<C>>>;

/// Returns a function that sends the name of each event with what `read` then reads of the
/// connection in `of`.
fn report<C, E: std::fmt::Debug>(
    of: &Shared<C>,
    read: impl Fn(&C) -> String + Send + 'static,
) -> (impl FnMut(E) + Send + 'static, Receiver<(String, String)>)
where
    C: Send + Sync + 'static,
{
    let of = Arc::clone(of);
    let (sender, reports): (Sender<(String, String)>, _) = mpsc::channel();
    let function = move |event: E| {
        let connection = of.wait().upgrade().expect("it is there");
        let name = format!("{event:?}");
        let name = name.split(['(', ' ']).next().unwrap_or_default().to_owned();
        // The test may be over.
        let _ = sender.send((name, read(&connection)));
    };
    (function, reports)
}

#[track_caller]
fn next(reports: &Receiver<(String, String)>) -> (String, String) {
    reports.recv_timeout(HANG_GUARD).expect("the reads answer")
}

/// Expects the event and these reads from the connection's own function, and then from the
/// function of another.
#[track_caller]
fn expect(reports: &[Receiver<(String, String)>; 2], event: &str, reads: &str) {
    for reports in reports {
        assert_eq!(next(reports), (event.to_owned(), reads.to_owned()));
    }
}

/// An input that names `to`, read by its own function and by another's.
fn inputs(
    ports: &Ports,
    to: &Port,
) -> ([Arc<InputConnection>; 2], [Receiver<(String, String)>; 2]) {
    let subject: Shared<InputConnection> = Arc::default();
    let config = InputConfig::port(to.identity.clone());
    let (own, own_reports) = report::<_, InputEvent>(&subject, read_input);
    let (other, other_reports) = report::<_, InputEvent>(&subject, read_input);
    let own = Arc::new(ports.connect_input(config.clone(), own));
    subject.set(Arc::downgrade(&own)).unwrap();
    // It is told of each thing after the first.
    let other = Arc::new(ports.connect_input(config, other));
    ([own, other], [own_reports, other_reports])
}

fn outputs(
    ports: &Ports,
    to: &Port,
) -> ([Arc<OutputConnection>; 2], [Receiver<(String, String)>; 2]) {
    let subject: Shared<OutputConnection> = Arc::default();
    let config = OutputConfig::port(to.identity.clone());
    let (own, own_reports) = report::<_, OutputEvent>(&subject, read_output);
    let (other, other_reports) = report::<_, OutputEvent>(&subject, read_output);
    let own = Arc::new(ports.connect_output(config.clone(), own));
    subject.set(Arc::downgrade(&own)).unwrap();
    let other = Arc::new(ports.connect_output(config, other));
    ([own, other], [own_reports, other_reports])
}

const RUNNING: &str = "Running open=[\"Keys\"] not_opened=[] error=None lost=0 all=false";
const MISSING: &str = "Lost(None) open=[] not_opened=[] error=None lost=0 all=false";

#[test]
fn an_input_reads_what_each_event_says() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.list(std::slice::from_ref(&keys));
    let (_connections, reports) = inputs(&ports, &keys);
    expect(&reports, "Opened", RUNNING);
    system.list(&[]);
    expect(&reports, "Closed", MISSING);
    expect(&reports, "Missing", MISSING);

    system.set_busy(&keys, true);
    system.list(std::slice::from_ref(&keys));
    let busy = Error::ResourceBusy;
    let not_opened = format!(
        "Lost(Some({busy:?})) open=[] not_opened=[(\"Keys\", \"{busy}\")] error=None lost=0 \
         all=false"
    );
    expect(&reports, "NotOpened", &not_opened);

    system.fail(Error::Closed);
    let ended = format!(
        "Ended({0:?}) open=[] not_opened=[] error=Some({0:?}) lost=0 all=false",
        Error::Closed
    );
    expect(&reports, "Ended", &ended);
}

#[test]
fn an_output_reads_what_each_event_says() {
    let system = FaultySystem::default();
    let ports = system.open();
    let synth = port(1, "Synth", PortDirection::Output);
    system.list(std::slice::from_ref(&synth));
    let (_connections, reports) = outputs(&ports, &synth);
    let to = &synth.identity;
    let running = format!("Running open=Some(\"Synth\") not_opened=[] error=None lost=0 to={to}");
    let missing = format!("Lost(None) open=None not_opened=[] error=None lost=0 to={to}");
    expect(&reports, "Opened", &running);
    system.list(&[]);
    expect(&reports, "Closed", &missing);
    expect(&reports, "Missing", &missing);

    system.set_busy(&synth, true);
    system.list(std::slice::from_ref(&synth));
    let busy = Error::ResourceBusy;
    let not_opened = format!(
        "Lost(Some({busy:?})) open=None not_opened=[(\"Synth\", \"{busy}\")] error=None lost=0 \
         to={to}"
    );
    expect(&reports, "NotOpened", &not_opened);

    system.fail(Error::Closed);
    let ended = format!(
        "Ended({0:?}) open=None not_opened=[] error=Some({0:?}) lost=0 to={to}",
        Error::Closed
    );
    expect(&reports, "Ended", &ended);
}

#[test]
fn an_input_reads_its_losses_as_it_is_told_of_them() {
    let system = FaultySystem::default();
    let builder = tutti_midi_connection::tutti_midi_os::Builder::new();
    let ports = system.open_with(builder.event_capacity(4));
    let keys = keyboard(1, "Keys");
    system.list(std::slice::from_ref(&keys));
    let subject: Shared<InputConnection> = Arc::default();
    let (mut function, reports) = report::<_, InputEvent>(&subject, |input: &InputConnection| {
        input.losses().total().to_string()
    });
    let (go_on, may_go_on) = mpsc::channel::<()>();
    let input = Arc::new(
        ports.connect_input(InputConfig::default(), move |event: InputEvent| {
            let is_packet = matches!(event, InputEvent::Received { .. });
            function(event);
            if is_packet {
                may_go_on
                    .recv_timeout(HANG_GUARD)
                    .expect("the test goes on");
            }
        }),
    );
    subject.set(Arc::downgrade(&input)).unwrap();
    assert_eq!(next(&reports), ("Opened".into(), "0".into()));
    std::thread::scope(|scope| {
        scope.spawn(|| system.play(&keys, note()));
        assert_eq!(next(&reports), ("Received".into(), "0".into()));
        // The function has the first. Four can wait, and two cannot.
        let sinks = scope.spawn(|| system.push(&keys, note(), 6));
        sinks.join().unwrap();
        for _ in 0..5 {
            go_on.send(()).unwrap();
        }
        system.notify(&keys);
    });
    for _ in 0..4 {
        assert_eq!(next(&reports).0, "Received");
    }
    assert_eq!(next(&reports), ("PacketsLost".into(), "2".into()));
}

#[test]
fn a_function_can_read_the_other_kind_of_connection_and_ports() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    let synth = port(2, "Synth", PortDirection::Output);
    system.list(&[keys.clone(), synth.clone()]);
    let config = OutputConfig::port(synth.identity.clone());
    let output = Arc::new(ports.connect_output(config, |_| {}));
    wait_until(|| output.open_port().is_some());
    let (sender, reports) = mpsc::channel();
    let ports_in_function = ports.clone();
    let output_in_function = Arc::clone(&output);
    let _input = ports.connect_input(InputConfig::default(), move |_| {
        let (ports, output) = (&ports_in_function, &output_in_function);
        output.release();
        ports.add_change_notifier(Notifiers::new().0.notifier().0);
        let listed = ports.ready().recv_timeout(HANG_GUARD).is_ok();
        let sent = output.send_at(Instant::now(), &[note()]).is_ok();
        let read = format!(
            "{} ports={} listed={listed} sent={sent} error={:?} {output:?}",
            read_output(output),
            ports.list().len(),
            ports.error(),
        );
        // The test may be over.
        let _ = sender.send(read);
    });
    let read = reports.recv_timeout(HANG_GUARD).expect("the calls return");
    assert!(read.starts_with("Running open=Some(\"Synth\")"), "{read}");
    assert!(
        read.contains("ports=2 listed=true sent=true error=None"),
        "{read}"
    );
}

#[test]
fn a_function_of_an_output_can_release_it() {
    let system = FaultySystem::default();
    let ports = system.open();
    let synth = port(1, "Synth", PortDirection::Output);
    system.list(std::slice::from_ref(&synth));
    let subject: Shared<OutputConnection> = Arc::default();
    let (function, reports) = report::<_, OutputEvent>(&subject, |output: &OutputConnection| {
        output.send_at(Instant::now(), &[note()]).unwrap();
        output.release();
        format!("{output:?}")
            .split(' ')
            .next()
            .unwrap_or_default()
            .to_owned()
    });
    let config = OutputConfig::port(synth.identity.clone());
    let output = Arc::new(ports.connect_output(config, function));
    subject.set(Arc::downgrade(&output)).unwrap();
    assert_eq!(next(&reports).0, "Opened");
    wait_until(|| system.delivered(&synth) == [note(), crate::note_end()]);
}

#[test]
fn a_function_of_an_input_can_drop_it_and_is_not_called_again() {
    let system = FaultySystem::default();
    let ports = system.open();
    // The function would be told of the second after the first.
    let (keys, pads) = (keyboard(1, "Keys"), keyboard(2, "Pads"));
    system.list(&[keys.clone(), pads.clone()]);
    let own: Arc<OnceLock<Mutex<Option<InputConnection>>>> = Arc::default();
    let (sender, events) = mpsc::channel();
    let in_function = Arc::clone(&own);
    let input = ports.connect_input(InputConfig::default(), move |event| {
        let dropped = in_function.wait().lock().unwrap().take();
        drop(dropped);
        // The test may be over.
        let _ = sender.send(format!("{event:?}"));
    });
    own.set(Mutex::new(Some(input))).unwrap();
    let first = events.recv_timeout(HANG_GUARD).expect("the drop returns");
    assert!(first.starts_with("Opened"), "{first}");
    // Its function is dropped, which closes the channel, and it is not called again.
    let after = events.recv_timeout(HANG_GUARD);
    assert_eq!(after, Err(mpsc::RecvTimeoutError::Disconnected));
    wait_until(|| system.count_open(&keys) + system.count_open(&pads) == 0);
}

#[test]
fn a_function_can_drop_the_last_handle_of_ports() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    system.list(std::slice::from_ref(&keys));
    let own: Arc<OnceLock<Mutex<Option<(InputConnection, Ports)>>>> = Arc::default();
    let (sender, events) = mpsc::channel();
    let in_function = Arc::clone(&own);
    let input = ports.connect_input(InputConfig::default(), move |_| {
        let dropped = in_function.wait().lock().unwrap().take();
        drop(dropped);
        // The test may be over.
        let _ = sender.send(());
    });
    assert!(own.set(Mutex::new(Some((input, ports)))).is_ok());
    events.recv_timeout(HANG_GUARD).expect("the drops return");
    wait_until(|| system.count_open(&keys) == 0);
}

#[test]
fn a_function_can_drop_an_output_whose_notes_are_then_ended() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    let synth = port(2, "Synth", PortDirection::Output);
    system.list(&[keys.clone(), synth.clone()]);
    let config = OutputConfig::port(synth.identity.clone());
    let output = ports.connect_output(config, |_| {});
    wait_until(|| output.open_port().is_some());
    output.send_at(Instant::now(), &[note()]).unwrap();
    let mut output = Some(output);
    let (_input, events) = {
        let (sender, events) = mpsc::channel();
        let input = ports.connect_input(InputConfig::default(), move |event| {
            drop(output.take());
            // The test may be over.
            let _ = sender.send(format!("{event:?}"));
        });
        (input, events)
    };
    events.recv_timeout(HANG_GUARD).expect("the drop returns");
    wait_until(|| system.delivered(&synth) == [note(), crate::note_end()]);
}

#[test]
fn the_reads_follow_the_list_while_another_port_is_being_opened() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (keys, pads) = (keyboard(1, "Keys"), keyboard(2, "Pads"));
    system.set_busy(&keys, true);
    system.list(std::slice::from_ref(&keys));
    let (input, events) = {
        let (sender, events) = mpsc::channel();
        let input = ports.connect_input(InputConfig::default(), move |event| {
            // The test may be over.
            let _ = sender.send(format!("{event:?}"));
        });
        (input, events)
    };
    let first = events.recv_timeout(HANG_GUARD).expect("it is told");
    assert!(first.starts_with("NotOpened"), "{first}");
    assert_eq!(input.ports_not_opened().len(), 1);
    let gate = system.close_open_gate();
    // The busy one is unplugged, of which there is no event, as another is plugged in.
    system.list(std::slice::from_ref(&pads));
    wait_until(|| input.ports_not_opened().is_empty());
    assert!(input.open_ports().is_empty());
    let state = input.state();
    assert!(matches!(state, ConnectionState::Opening), "{state:?}");
    drop(gate);
    let next = events.recv_timeout(HANG_GUARD).expect("it is told");
    assert!(next.starts_with("Opened"), "{next}");
}

#[test]
fn a_function_that_connects_panics_and_its_connection_ends() {
    let system = FaultySystem::default();
    let ports = system.open();
    let keys = keyboard(1, "Keys");
    let synth = port(2, "Synth", PortDirection::Output);
    system.list(&[keys.clone(), synth.clone()]);
    let in_function = ports.clone();
    let input = ports.connect_input(InputConfig::default(), move |_| {
        let _connection = in_function.connect_input(InputConfig::default(), |_| {});
    });
    let config = OutputConfig::port(synth.identity.clone());
    let in_function = ports.clone();
    let to = config.clone();
    let output = ports.connect_output(config, move |_| {
        let _connection = in_function.connect_output(to.clone(), |_| {});
    });
    wait_until(|| input.error().is_some() && output.error().is_some());
    assert!(matches!(input.error(), Some(Error::Panicked)));
    assert!(matches!(output.error(), Some(Error::Panicked)));
}
