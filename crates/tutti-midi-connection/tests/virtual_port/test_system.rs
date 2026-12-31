//! The cases that only the test's MIDI system can play: a system that refuses, fails or closes a
//! port, and what runs inside a function.

use std::cell::Cell;
use std::sync::mpsc::{self, TrySendError};
use std::sync::{Arc, OnceLock, Weak};
use std::thread;
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::testing::TestSystem;
use tutti_midi_connection::tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
use tutti_midi_connection::tutti_midi_os::tutti_ump::discovery::{
    Capabilities, Endpoint, Protocols,
};
use tutti_midi_connection::tutti_midi_os::tutti_ump::midi1::device_inquiry::IdentityReply;
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_connection::tutti_midi_os::tutti_ump::{Instant as ClientInstant, Ump};
use tutti_midi_connection::tutti_midi_os::{Error, OsPortIdentity, Port, PortDirection, SavedPort};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{
    ConnectionState, InputConfig, InputEvent, OutputConfig, OutputConnection, Ports, VirtualPort,
};

use crate::reporting;
use crate::support::{
    HANG_GUARD, InputWithEvents, OutputWithEvents, endpoint_speaking, main_thread, note_off,
    note_on, publish, wait_until, wait_until_thrown_away,
};

macro_rules! cases {
    ($($name:ident),* $(,)?) => {
        pub(crate) const ALL: &[(&str, fn())] = &[$((stringify!($name), $name)),*];
    };
}

cases![
    ends_that_are_refused_are_offered_again_while_the_port_is_up,
    a_close_offers_refused_ends_until_they_are_taken,
    a_drop_gives_up_ends_that_stay_refused_and_counts_them,
    one_note_more_than_the_record_keeps_is_full,
    arrivals_past_the_queue_are_told_as_lost,
    arrivals_that_a_midi_1_port_does_not_take_are_told_as_lost,
    a_port_that_the_system_closes_is_told_once,
    a_port_that_fails_to_send_is_told_once,
    a_failure_of_the_system_ends_the_port,
    a_function_that_panics_ends_its_connection_and_leaves_the_port,
    a_port_can_be_published_and_closed_in_a_function,
    no_function_is_called_from_inside_publish_or_close,
    a_second_ports_neither_sees_the_port_nor_takes_its_name,
    a_device_of_the_same_name_does_not_stand_in_for_a_published_port,
    a_close_does_not_end_a_scheduled_note_before_it_starts,
    a_connection_that_opens_before_the_first_list_is_running,
    a_port_without_a_name_has_that_of_the_client,
];

/// A published port of the name "Synth", with `Ports`, what it is in the system, and what it
/// sends.
struct PublishedSynth {
    system: TestSystem,
    ports: Ports,
    port: VirtualPort,
    listed: Port,
    sent: mpsc::Receiver<(ClientInstant, Ump)>,
}

impl PublishedSynth {
    fn new() -> Self {
        Self::on(TestSystem::new())
    }

    fn on(system: TestSystem) -> Self {
        let ports = Ports::open_with(system.builder()).expect("a client");
        let port = publish(&ports, "Synth");
        let listed = system.published().remove(0);
        let sent = system.sent(&listed);
        Self {
            system,
            ports,
            port,
            listed,
            sent,
        }
    }

    fn next_packet(&self) -> Ump {
        let sent = self.sent.recv_timeout(HANG_GUARD);
        sent.expect("a packet is sent").1
    }

    fn packets_so_far(&self) -> Vec<Ump> {
        self.sent.try_iter().map(|(_, packet)| packet).collect()
    }
}

fn ends_that_are_refused_are_offered_again_while_the_port_is_up() {
    let published = PublishedSynth::new();
    let output = OutputWithEvents::open(&published.ports, &published.port);
    output.send_now(&[note_on(60)]);
    published.system.set_full(&published.listed, true);
    output.connection.release();
    assert_eq!(published.packets_so_far(), [note_on(60)]);
    published.system.set_full(&published.listed, false);
    // Nobody calls the connection again: the thread of `Ports` offers the end.
    assert_eq!(published.next_packet(), note_off(60));
}

fn a_close_offers_refused_ends_until_they_are_taken() {
    let published = PublishedSynth::new();
    let output = OutputWithEvents::open(&published.ports, &published.port);
    output.send_now(&[note_on(60)]);
    published.system.set_full(&published.listed, true);
    let (system, listed) = (published.system.clone(), published.listed.clone());
    let connection = Arc::new(output.connection);
    let probe = Arc::clone(&connection);
    let room_is_made = thread::spawn(move || {
        // A connection is disconnected once the close has begun.
        wait_until("it closes", || {
            matches!(
                probe.send_at(Instant::now(), &[]),
                Err(TrySendError::Disconnected(_))
            )
        });
        system.set_full(&listed, false);
    });
    published.port.close().expect("it closes");
    room_is_made.join().expect("room is made");
    let sent: Vec<Ump> = published
        .sent
        .try_iter()
        .map(|(_, packet)| packet)
        .collect();
    assert_eq!(sent, [note_on(60), note_off(60)]);
    assert_eq!(connection.losses().lost, 0);
}

fn a_drop_gives_up_ends_that_stay_refused_and_counts_them() {
    let published = PublishedSynth::new();
    let output = OutputWithEvents::open(&published.ports, &published.port);
    let dropped = OutputWithEvents::open(&published.ports, &published.port);
    output.send_now(&[note_on(60), note_on(61)]);
    dropped.send_now(&[note_on(62)]);
    published.system.set_full(&published.listed, true);
    // Its connection is gone and its end still waits.
    drop(dropped);
    let started = Instant::now();
    drop(published.port);
    // It offers them for a second before it gives up.
    assert!(started.elapsed() >= std::time::Duration::from_millis(900));
    assert_eq!(
        published
            .sent
            .try_iter()
            .map(|(_, p)| p)
            .collect::<Vec<_>>(),
        [note_on(60), note_on(61), note_on(62)]
    );
    assert_eq!(output.connection.losses().lost, 2);
    assert_eq!(published.system.published(), []);
}

fn one_note_more_than_the_record_keeps_is_full() {
    let published = PublishedSynth::new();
    let output = OutputWithEvents::open(&published.ports, &published.port);
    let keys = (0..1024_u32).map(|note| {
        let (channel, key) = (note / 128, note % 128);
        Ump::masked([0x2090_0064 | channel << 16 | key << 8, 0, 0, 0])
    });
    output.send_now(&keys.collect::<Vec<_>>());
    let one_more = [Ump::masked([0x2098_0064, 0, 0, 0])];
    let refused = output.connection.send_at(Instant::now(), &one_more);
    assert!(matches!(refused, Err(TrySendError::Full(packets)) if packets == one_more));
}

fn arrivals_past_the_queue_are_told_as_lost() {
    let system = TestSystem::new();
    let ports = Ports::open_with(system.builder().event_capacity(4)).expect("a client");
    let port = publish(&ports, "Synth");
    let listed = system.published().remove(0);
    // Ten at once, with nothing connected and room for four: some are lost before the connection
    // is there, and it is not told of them. How many depends on how fast the others are thrown
    // away.
    let notes: Vec<Ump> = (0..10).map(note_on).collect();
    wait_until("something is lost", || {
        assert!(system.receive(&listed, &notes));
        port.losses().lost > 0
    });
    let lost_before = port.losses().lost;
    wait_until_thrown_away(&ports, &port);
    let (sender, events) = mpsc::channel();
    let (go_on, wait) = mpsc::channel::<()>();
    let mut is_first = true;
    let input = ports.connect_input(InputConfig::port(&port), move |event| {
        let is_packet = matches!(event, InputEvent::Received { .. });
        let _ = sender.send(event);
        if is_packet && std::mem::take(&mut is_first) {
            // Meanwhile nothing is taken out of the queue.
            wait.recv_timeout(HANG_GUARD).expect("the case goes on");
        }
    });
    let next = || events.recv_timeout(HANG_GUARD).expect("an event comes");
    assert!(matches!(next(), InputEvent::Opened(_)));
    let receive = |count: u32| {
        let (system, listed) = (system.clone(), listed.clone());
        let notes: Vec<Ump> = (0..count).map(note_on).collect();
        thread::spawn(move || system.receive(&listed, &notes))
    };
    let first = receive(1);
    assert!(matches!(next(), InputEvent::Received { .. }));
    let ten = receive(10);
    wait_until("six more are lost", || {
        port.losses().lost >= lost_before + 6
    });
    go_on.send(()).expect("the function waits");
    first.join().expect("received");
    ten.join().expect("received");
    let (mut received, mut lost) = (0, 0);
    while received < 4 || lost < 6 {
        match next() {
            InputEvent::Received { .. } => received += 1,
            InputEvent::PacketsLost { losses, .. } => lost += losses.lost,
            event => panic!("{event:?}"),
        }
    }
    assert_eq!((received, lost), (4, 6));
    assert_eq!(input.losses().lost, 6);
}

fn arrivals_that_a_midi_1_port_does_not_take_are_told_as_lost() {
    let published = PublishedSynth::new();
    let input = InputWithEvents::open(&published.ports, &published.port);
    let midi_2_note = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    published
        .system
        .receive(&published.listed, &[midi_2_note, note_on(62)]);
    let mut lost = 0;
    let mut packets = Vec::new();
    while lost < 1 || packets.is_empty() {
        match input.next_event() {
            InputEvent::Received { packet, .. } => packets.push(packet),
            InputEvent::PacketsLost { losses, .. } => lost += losses.lost,
            event => panic!("{event:?}"),
        }
    }
    assert_eq!((packets, lost), (vec![note_on(62)], 1));
    assert_eq!(published.port.losses().lost, 1);
}

/// What the two connections to a port that fails are told, and what follows.
fn check_a_port_that_fails(fail: fn(&TestSystem, &Port)) {
    let published = PublishedSynth::new();
    let PublishedSynth {
        system,
        ports,
        port,
        listed,
        sent,
    } = published;
    let input = InputWithEvents::open(&ports, &port);
    let output = OutputWithEvents::open(&ports, &port);
    output.send_now(&[note_on(60)]);
    fail(&system, &listed);
    let is_the_failure = |error: Option<Error>| {
        assert!(
            matches!(error, Some(Error::Unsupported("the port broke"))),
            "{error:?}"
        );
    };
    wait_until("the port ends", || port.error().is_some());
    assert!(matches!(port.state(), ConnectionState::Ended(_)));
    is_the_failure(port.error());
    is_the_failure(input.expect_closed());
    is_the_failure(output.expect_closed());
    wait_until("the output waits", || output.is_waiting());
    let refused = output.connection.send_at(Instant::now(), &[note_on(61)]);
    assert!(matches!(refused, Err(TrySendError::Disconnected(_))));
    // Once, and it is not opened again.
    drop(port);
    assert!(
        input
            .events
            .try_iter()
            .all(|e| matches!(e, InputEvent::Missing))
    );
    assert!(
        output
            .events
            .try_iter()
            .all(|e| matches!(e, tutti_midi_connection::OutputEvent::Missing))
    );
    assert_eq!(
        sent.try_iter()
            .map(|(_, packet)| packet)
            .collect::<Vec<_>>(),
        [note_on(60)]
    );
    // Its end waits for the port to be published again, as for a device.
    let _port = publish(&ports, "Synth");
    let listed = system.published().remove(0);
    let sent = system.sent(&listed);
    output.expect_opened();
    let first = sent.recv_timeout(HANG_GUARD).expect("the end is sent").1;
    assert_eq!(first, note_off(60));
}

fn a_port_that_the_system_closes_is_told_once() {
    check_a_port_that_fails(|system, port| {
        system.fail_input(port, Error::Unsupported("the port broke"));
    });
}

fn a_port_that_fails_to_send_is_told_once() {
    check_a_port_that_fails(|system, port| {
        system.fail_output(port, Error::Unsupported("the port broke"));
    });
}

fn a_failure_of_the_system_ends_the_port() {
    let published = PublishedSynth::new();
    let input = InputWithEvents::open(&published.ports, &published.port);
    published
        .system
        .fail(Error::Unsupported("the system broke"));
    loop {
        match input.next_event() {
            InputEvent::Ended(Error::Unsupported("the system broke")) => break,
            InputEvent::Closed { .. } => {}
            // The port may be gone from the list before the connection hears of the failure.
            InputEvent::Missing => {}
            event => panic!("{event:?}"),
        }
    }
    assert!(matches!(published.port.state(), ConnectionState::Ended(_)));
    assert!(matches!(
        published.port.error(),
        Some(Error::Unsupported("the system broke"))
    ));
    drop(published.port);
    assert_eq!(input.events.try_iter().count(), 0);
}

fn a_function_that_panics_ends_its_connection_and_leaves_the_port() {
    let published = PublishedSynth::new();
    let ports = &published.ports;
    let panicking = ports.connect_input(InputConfig::port(&published.port), |event| {
        if matches!(event, InputEvent::Received { .. }) {
            panic!("on purpose");
        }
    });
    let input = InputWithEvents::open(ports, &published.port);
    wait_until("it opens", || panicking.open_ports().len() == 1);
    published.system.receive(&published.listed, &[note_on(70)]);
    assert_eq!(input.next_packet(), note_on(70));
    wait_until("it ends", || panicking.error().is_some());
    assert!(matches!(panicking.error(), Some(Error::Panicked)));
    assert!(matches!(published.port.state(), ConnectionState::Running));
    published.system.receive(&published.listed, &[note_off(70)]);
    assert_eq!(input.next_packet(), note_off(70));

    // The notes that such a function sent are ended at the port.
    let own: Arc<OnceLock<Weak<OutputConnection>>> = Arc::default();
    let own_in_function = Arc::clone(&own);
    let config = OutputConfig::port(&published.port);
    let sending = Arc::new(ports.connect_output(config, move |_| {
        let sending = own_in_function.wait().upgrade().expect("it is there");
        sending
            .send_at(Instant::now(), &[note_on(72)])
            .expect("sent");
        panic!("on purpose");
    }));
    own.set(Arc::downgrade(&sending)).expect("set once");
    assert_eq!(published.next_packet(), note_on(72));
    assert_eq!(published.next_packet(), note_off(72));
}

fn a_port_can_be_published_and_closed_in_a_function() {
    let system = TestSystem::new();
    let keyboard = system.plug_in("Keyboard", PortDirection::Input);
    let ports = Ports::open_with(system.builder()).expect("a client");
    let (sender, results) = mpsc::channel();
    let publisher = ports.clone();
    let _connection = ports.connect_input(InputConfig::default(), move |event| {
        // Publishing can only be tried where the system delivers on the main thread.
        if let InputEvent::Received { .. } = event
            && let Some(main) = MainThreadMarker::new()
        {
            let published = publisher.publish(main, &endpoint_speaking("Inner", Protocol::Midi1));
            let _ = sender.send(published.and_then(VirtualPort::close));
        }
    });
    let mut result = None;
    wait_until("it is tried", || {
        // It delivers on the thread that calls, which is the main thread.
        system.receive(&keyboard, &[note_on(60)]);
        result = results.try_recv().ok();
        result.is_some()
    });
    result.expect("tried").expect("published and closed");
    assert_eq!(system.published(), []);
    // Neither the name nor the port is left.
    let _port = publish(&ports, "Inner");
}

thread_local! {
    static IS_IN_CALL: Cell<bool> = const { Cell::new(false) };
}

fn no_function_is_called_from_inside_publish_or_close() {
    let system = TestSystem::new();
    let keyboard = system.plug_in("Keyboard", PortDirection::Input);
    let ports = Ports::open_with(reporting::builder(&system)).expect("a client");
    let (sender, events) = mpsc::channel();
    let _connection = ports.connect_input(InputConfig::port(&keyboard), move |event| {
        let _ = sender.send((event, IS_IN_CALL.get()));
    });
    let (event, _) = events.recv_timeout(HANG_GUARD).expect("it opens");
    assert!(matches!(event, InputEvent::Opened(_)), "{event:?}");
    let in_call = |call: &mut dyn FnMut()| {
        IS_IN_CALL.set(true);
        call();
        IS_IN_CALL.set(false);
        let (event, is_in_call) = events.recv_timeout(HANG_GUARD).expect("it arrives");
        assert!(matches!(event, InputEvent::Received { .. }), "{event:?}");
        assert!(!is_in_call, "the function was called from inside the call");
    };
    let mut port = None;
    in_call(&mut || port = Some(publish(&ports, "Synth")));
    // A connection to the port, which the close takes off it.
    let saved = SavedPort::from(port.as_ref().expect("published"));
    let (sender, closed_in_call) = mpsc::channel();
    let _to_port = ports.connect_input(InputConfig::port(saved), move |event| {
        if matches!(event, InputEvent::Opened(_) | InputEvent::Closed { .. }) {
            let _ = sender.send(IS_IN_CALL.get());
        }
    });
    assert!(!closed_in_call.recv_timeout(HANG_GUARD).expect("it opens"));
    in_call(&mut || {
        port.take()
            .expect("it was published")
            .close()
            .expect("closed")
    });
    assert!(!closed_in_call.recv_timeout(HANG_GUARD).expect("it closes"));
}

fn a_second_ports_neither_sees_the_port_nor_takes_its_name() {
    let published = PublishedSynth::new();
    let system = TestSystem::new();
    let second = Ports::open_with(system.builder()).expect("a client");
    let refused = second.publish(main_thread(), &endpoint_speaking("Synth", Protocol::Midi1));
    assert!(matches!(refused, Err(Error::NameInUse(_))), "{refused:?}");
    let input = InputWithEvents::connect(&second, InputConfig::port(&published.port));
    assert!(matches!(input.next_event(), InputEvent::Missing));
    assert!(matches!(
        input.connection.state(),
        ConnectionState::Lost(None)
    ));
}

fn a_device_of_the_same_name_does_not_stand_in_for_a_published_port() {
    let system = TestSystem::new();
    system.plug_in("Synth", PortDirection::Input);
    let ports = Ports::open_with(system.builder()).expect("a client");
    let saved = SavedPort::new(OsPortIdentity::Published("Synth".to_owned()), "Synth");
    let mut config = InputConfig::port(saved);
    config.accepts_same_name = true;
    let input = InputWithEvents::connect(&ports, config);
    assert!(matches!(input.next_event(), InputEvent::Missing));
    let _port = publish(&ports, "Synth");
    input.expect_opened();
    let open = input.connection.open_ports();
    assert_eq!(open[0].identity, OsPortIdentity::Published("Synth".into()));
}

fn a_close_does_not_end_a_scheduled_note_before_it_starts() {
    let published = PublishedSynth::new();
    let output = OutputWithEvents::open(&published.ports, &published.port);
    let at = Instant::now() + Duration::from_millis(100);
    output
        .connection
        .send_at(at, &[note_on(60)])
        .expect("there is room");
    let PublishedSynth { port, sent, .. } = published;
    port.close().expect("it closes");
    let sent: Vec<_> = sent.try_iter().collect();
    let [(on_at, on), (off_at, off)] = sent[..] else {
        panic!("{sent:?}");
    };
    assert_eq!([on, off], [note_on(60), note_off(60)]);
    assert!(off_at >= on_at);
}

fn a_connection_that_opens_before_the_first_list_is_running() {
    let system = TestSystem::new().without_first_list();
    let ports = Ports::open_with(system.builder()).expect("a client");
    let port = publish(&ports, "Synth");
    let output = OutputWithEvents::open(&ports, &port);
    let input = InputWithEvents::open(&ports, &port);
    assert!(matches!(
        output.connection.state(),
        ConnectionState::Running
    ));
    assert!(matches!(input.connection.state(), ConnectionState::Running));
}

fn a_port_without_a_name_has_that_of_the_client() {
    let system = TestSystem::new();
    let ports = Ports::open_with(system.builder().name("My Synth")).expect("a client");
    let endpoint = Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi1)
        .identity(IdentityReply::MIDI2_NON_COMMERCIAL)
        .build()
        .expect("an Endpoint");
    let port = ports.publish(main_thread(), &endpoint).expect("a port");
    let saved = SavedPort::from(&port);
    assert_eq!(saved.name, "My Synth");
    assert_eq!(
        saved.identity,
        OsPortIdentity::Published("My Synth".to_owned())
    );
    assert_eq!(system.published()[0].name, "My Synth");
    let refused = ports.publish(main_thread(), &endpoint);
    assert!(
        matches!(&refused, Err(Error::NameInUse(name)) if name == "My Synth"),
        "{refused:?}"
    );
}
