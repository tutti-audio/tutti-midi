use std::cell::Cell;
use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::thread;
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::testing::TestSystem;
use tutti_midi_connection::tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
use tutti_midi_connection::tutti_midi_os::tutti_ump::discovery::{
    Capabilities, Endpoint, Protocols,
};
use tutti_midi_connection::tutti_midi_os::tutti_ump::midi1::device_inquiry::IdentityReply;
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::{EndpointName, Protocol};
use tutti_midi_connection::tutti_midi_os::tutti_ump::{Instant as ClientInstant, Ump};
use tutti_midi_connection::tutti_midi_os::{Error, Port, PortDirection};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{
    ConnectionState, InputConfig, InputEvent, Ports, VirtualPort, VirtualPortEvent,
};

use crate::reporting;

/// A bound that only guards a hang.
const HANG_GUARD: Duration = Duration::from_secs(30);

pub(crate) const ALL: &[(&str, fn())] = &[
    (
        "a_published_port_receives_and_sends",
        a_published_port_receives_and_sends,
    ),
    (
        "a_drop_ends_the_notes_and_removes_the_port",
        a_drop_ends_the_notes_and_removes_the_port,
    ),
    (
        "a_close_ends_a_scheduled_note_no_earlier_than_it_starts",
        a_close_ends_a_scheduled_note_no_earlier_than_it_starts,
    ),
    (
        "ends_that_are_refused_are_offered_again_while_the_port_is_up",
        ends_that_are_refused_are_offered_again_while_the_port_is_up,
    ),
    (
        "a_close_offers_refused_ends_until_they_are_taken",
        a_close_offers_refused_ends_until_they_are_taken,
    ),
    (
        "a_drop_gives_up_ends_that_stay_refused_and_counts_them",
        a_drop_gives_up_ends_that_stay_refused_and_counts_them,
    ),
    (
        "one_note_more_than_the_record_keeps_is_full",
        one_note_more_than_the_record_keeps_is_full,
    ),
    (
        "a_sender_of_a_closed_port_is_disconnected",
        a_sender_of_a_closed_port_is_disconnected,
    ),
    (
        "arrivals_past_the_queue_are_told_as_lost",
        arrivals_past_the_queue_are_told_as_lost,
    ),
    (
        "a_port_that_fails_says_so_once",
        a_port_that_fails_says_so_once,
    ),
    (
        "a_failure_of_the_system_ends_the_port",
        a_failure_of_the_system_ends_the_port,
    ),
    (
        "a_function_that_panics_ends_the_port_and_its_notes",
        a_function_that_panics_ends_the_port_and_its_notes,
    ),
    (
        "publishing_from_a_function_panics",
        publishing_from_a_function_panics,
    ),
    (
        "no_function_is_called_from_inside_publish_or_close",
        no_function_is_called_from_inside_publish_or_close,
    ),
];

fn packet(word: u32) -> Ump {
    Ump::masked([word, 0, 0, 0])
}

/// A MIDI 1.0 Note On of `key` on the first channel.
pub(crate) fn note_on(key: u32) -> Ump {
    packet(0x2090_0064 | key << 8)
}

/// The Note Off of `key` that ends a note: with the release velocity 64, as for one whose own is
/// not known.
fn note_off(key: u32) -> Ump {
    packet(0x2080_0040 | key << 8)
}

fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("the cases run on the main thread")
}

fn endpoint() -> Endpoint {
    Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi1)
        .identity(IdentityReply::MIDI2_NON_COMMERCIAL)
        .name(EndpointName::new("Synth").expect("a name"))
        .build()
        .expect("an Endpoint")
}

struct Rig {
    system: TestSystem,
    ports: Ports,
}

impl Rig {
    fn new() -> Self {
        let system = TestSystem::new();
        let ports = Ports::open_with(system.builder()).expect("a client");
        Self { system, ports }
    }

    /// Publishes a port, and returns it with what it is in the system and its events.
    fn publish(&self) -> (VirtualPort, Port, Receiver<VirtualPortEvent>) {
        let (sender, events) = mpsc::channel();
        let published = self
            .ports
            .publish(main_thread(), &endpoint(), move |event| {
                // The case may be over.
                let _ = sender.send(event);
            })
            .expect("a port");
        let port = self.system.published().remove(0);
        (published, port, events)
    }
}

fn sent_now(port: &VirtualPort, packets: &[Ump]) {
    port.sender()
        .send_at(Instant::now(), packets)
        .expect("there is room");
}

fn taken(sent: &Receiver<(ClientInstant, Ump)>) -> (ClientInstant, Ump) {
    sent.recv_timeout(HANG_GUARD).expect("a packet is sent")
}

fn packets(sent: &Receiver<(ClientInstant, Ump)>) -> Vec<Ump> {
    sent.try_iter().map(|(_, packet)| packet).collect()
}

fn a_published_port_receives_and_sends() {
    let rig = Rig::new();
    let (port, listed, events) = rig.publish();
    assert_eq!(listed.name, "Synth");
    assert_eq!(listed.direction, PortDirection::Bidirectional);
    assert_eq!(port.protocol(), Protocol::Midi1);
    assert!(matches!(port.state(), ConnectionState::Running));
    assert!(rig.ports.list().is_empty());

    let before = Instant::now();
    assert!(rig.system.receive(&listed, &[note_on(60)]));
    let event = events.recv_timeout(HANG_GUARD).expect("it arrives");
    let VirtualPortEvent::Received { at, packet, .. } = event else {
        panic!("{event:?}");
    };
    assert_eq!(packet, note_on(60));
    assert!(before <= at && at <= Instant::now());

    let sent = rig.system.sent(&listed);
    sent_now(&port, &[note_on(62), note_off(62)]);
    assert_eq!(packets(&sent), [note_on(62), note_off(62)]);
    assert_eq!(port.losses().lost, 0);
    assert_eq!(port.sender().losses().lost, 0);
}

fn a_drop_ends_the_notes_and_removes_the_port() {
    let rig = Rig::new();
    let (port, listed, _events) = rig.publish();
    let sent = rig.system.sent(&listed);
    sent_now(&port, &[note_on(60)]);
    drop(port);
    assert_eq!(packets(&sent), [note_on(60), note_off(60)]);
    assert_eq!(rig.system.published(), []);
}

fn a_close_ends_a_scheduled_note_no_earlier_than_it_starts() {
    let rig = Rig::new();
    let (port, listed, _events) = rig.publish();
    let sent = rig.system.sent(&listed);
    let at = Instant::now() + Duration::from_millis(100);
    port.sender()
        .send_at(at, &[note_on(60)])
        .expect("there is room");
    port.close().expect("it closes");
    let (on_at, on) = taken(&sent);
    let (off_at, off) = taken(&sent);
    assert_eq!([on, off], [note_on(60), note_off(60)]);
    assert!(off_at >= on_at);
}

fn ends_that_are_refused_are_offered_again_while_the_port_is_up() {
    let rig = Rig::new();
    let (port, listed, _events) = rig.publish();
    let sent = rig.system.sent(&listed);
    sent_now(&port, &[note_on(60)]);
    rig.system.set_full(&listed, true);
    port.sender().release();
    assert_eq!(packets(&sent), [note_on(60)]);
    rig.system.set_full(&listed, false);
    // Nobody calls the port again: the thread of `Ports` offers the end.
    assert_eq!(taken(&sent).1, note_off(60));
}

fn a_close_offers_refused_ends_until_they_are_taken() {
    let rig = Rig::new();
    let (port, listed, _events) = rig.publish();
    let sent = rig.system.sent(&listed);
    sent_now(&port, &[note_on(60)]);
    rig.system.set_full(&listed, true);
    let sender = port.sender();
    let probe = sender.clone();
    let system = rig.system.clone();
    let full = listed.clone();
    let room_is_made = thread::spawn(move || {
        // A sender is disconnected once the close has begun.
        let start = Instant::now();
        while !matches!(
            probe.send_at(Instant::now(), &[]),
            Err(TrySendError::Disconnected(_))
        ) {
            assert!(start.elapsed() < HANG_GUARD, "it does not close");
            thread::yield_now();
        }
        system.set_full(&full, false);
    });
    port.close().expect("it closes");
    room_is_made.join().expect("room is made");
    assert_eq!(packets(&sent), [note_on(60), note_off(60)]);
    assert_eq!(sender.losses().lost, 0);
}

fn a_drop_gives_up_ends_that_stay_refused_and_counts_them() {
    let rig = Rig::new();
    let (port, listed, _events) = rig.publish();
    let sent = rig.system.sent(&listed);
    let sender = port.sender();
    sent_now(&port, &[note_on(60), note_on(61)]);
    rig.system.set_full(&listed, true);
    drop(port);
    assert_eq!(packets(&sent), [note_on(60), note_on(61)]);
    assert_eq!(sender.losses().lost, 2);
    assert_eq!(rig.system.published(), []);
}

fn one_note_more_than_the_record_keeps_is_full() {
    let rig = Rig::new();
    let (port, _listed, _events) = rig.publish();
    let sender = port.sender();
    let keys = (0..1024_u32).map(|note| {
        let (channel, key) = (note / 128, note % 128);
        packet(0x2090_0064 | channel << 16 | key << 8)
    });
    let keys: Vec<Ump> = keys.collect();
    sent_now(&port, &keys);
    let one_more = [packet(0x2098_0064)];
    let refused = sender.send_at(Instant::now(), &one_more);
    assert!(matches!(refused, Err(TrySendError::Full(packets)) if packets == one_more));
}

fn a_sender_of_a_closed_port_is_disconnected() {
    let rig = Rig::new();
    let (port, listed, _events) = rig.publish();
    let sent = rig.system.sent(&listed);
    let sender = port.sender();
    port.close().expect("it closes");
    let refused = sender.send_at(Instant::now(), &[note_on(60)]);
    assert!(
        matches!(refused, Err(TrySendError::Disconnected(packets)) if packets == [note_on(60)])
    );
    // What is given up now can be ended by nobody.
    sender.give_up(&[note_off(60), note_off(61)]);
    sender.release();
    assert_eq!(sender.losses().lost, 2);
    assert_eq!(packets(&sent), []);
}

fn arrivals_past_the_queue_are_told_as_lost() {
    let system = TestSystem::new();
    let ports = Ports::open_with(system.builder().event_capacity(4)).expect("a client");
    let (sender, events) = mpsc::channel();
    let (go_on, wait) = mpsc::channel::<()>();
    let mut is_first = true;
    let port = ports
        .publish(main_thread(), &endpoint(), move |event| {
            let _ = sender.send(event);
            if std::mem::take(&mut is_first) {
                // Meanwhile nothing is taken out of the queue.
                wait.recv_timeout(HANG_GUARD).expect("the case goes on");
            }
        })
        .expect("a port");
    let listed = system.published().remove(0);
    let receive = |count: u32| {
        let (system, listed) = (system.clone(), listed.clone());
        let notes: Vec<Ump> = (0..count).map(note_on).collect();
        thread::spawn(move || system.receive(&listed, &notes))
    };
    let first = receive(1);
    events.recv_timeout(HANG_GUARD).expect("it arrives");
    let ten = receive(10);
    let start = Instant::now();
    while port.losses().lost < 6 {
        assert!(start.elapsed() < HANG_GUARD, "nothing is lost");
        thread::yield_now();
    }
    go_on.send(()).expect("the function waits");
    first.join().expect("received");
    ten.join().expect("received");
    let (mut received, mut lost) = (0, 0);
    while received < 4 || lost < 6 {
        match events.recv_timeout(HANG_GUARD).expect("an event comes") {
            VirtualPortEvent::Received { .. } => received += 1,
            VirtualPortEvent::PacketsLost { losses, .. } => lost += losses.lost,
            event => panic!("{event:?}"),
        }
    }
    drop(port);
    assert_eq!((received, lost), (4, 6));
    assert_eq!(events.iter().count(), 0);
}

fn a_port_that_fails_says_so_once() {
    let rig = Rig::new();
    let (port, listed, events) = rig.publish();
    let sender = port.sender();
    sent_now(&port, &[note_on(60)]);
    rig.system
        .fail_input(&listed, Error::Unsupported("the port broke"));
    let event = events.recv_timeout(HANG_GUARD).expect("it says so");
    assert!(
        matches!(
            event,
            VirtualPortEvent::Ended(Error::Unsupported("the port broke"))
        ),
        "{event:?}"
    );
    assert!(matches!(port.state(), ConnectionState::Ended(_)));
    assert!(matches!(sender.state(), ConnectionState::Ended(_)));
    assert!(port.error().is_some() && sender.error().is_some());
    let refused = sender.send_at(Instant::now(), &[note_on(61)]);
    assert!(matches!(refused, Err(TrySendError::Disconnected(_))));
    // The system then fails as a whole, which is another read of the port.
    rig.system.fail(Error::Unsupported("the system broke"));
    drop(port);
    // Its end of the note could not be sent.
    assert_eq!(sender.losses().lost, 1);
    assert_eq!(events.iter().count(), 0);
}

fn a_failure_of_the_system_ends_the_port() {
    let rig = Rig::new();
    let (port, _listed, events) = rig.publish();
    let sender = port.sender();
    rig.system.fail(Error::Unsupported("the system broke"));
    let event = events.recv_timeout(HANG_GUARD).expect("it says so");
    assert!(
        matches!(
            event,
            VirtualPortEvent::Ended(Error::Unsupported("the system broke"))
        ),
        "{event:?}"
    );
    assert!(matches!(port.state(), ConnectionState::Ended(_)));
    let refused = sender.send_at(Instant::now(), &[note_on(60)]);
    assert!(matches!(refused, Err(TrySendError::Disconnected(_))));
    drop(port);
    assert_eq!(events.iter().count(), 0);
}

fn a_function_that_panics_ends_the_port_and_its_notes() {
    let rig = Rig::new();
    let port = rig
        .ports
        .publish(main_thread(), &endpoint(), |_| panic!("on purpose"))
        .expect("a port");
    let listed = rig.system.published().remove(0);
    let sent = rig.system.sent(&listed);
    let sender = port.sender();
    sent_now(&port, &[note_on(60)]);
    assert_eq!(taken(&sent).1, note_on(60));
    rig.system.receive(&listed, &[note_on(70)]);
    assert_eq!(taken(&sent).1, note_off(60));
    // It waits for what ends the port.
    let refused = sender.send_at(Instant::now(), &[note_on(61)]);
    assert!(matches!(refused, Err(TrySendError::Disconnected(_))));
    assert!(matches!(
        port.state(),
        ConnectionState::Ended(Error::Panicked)
    ));
    assert!(matches!(port.error(), Some(Error::Panicked)));
}

fn publishing_from_a_function_panics() {
    let rig = Rig::new();
    let keyboard = rig.system.plug_in("Keyboard", PortDirection::Input);
    let (sender, results) = mpsc::channel();
    let ports = rig.ports.clone();
    let _connection = rig
        .ports
        .connect_input(InputConfig::default(), move |event| {
            // Publishing can only be tried where the system delivers on the main thread.
            if let InputEvent::Received { .. } = event
                && let Some(main) = MainThreadMarker::new()
            {
                let call = || ports.publish(main, &endpoint(), |_| {}).map(drop);
                let result = panic::catch_unwind(AssertUnwindSafe(call));
                let _ = sender.send(result.is_err());
            }
        });
    let start = Instant::now();
    let is_refused = loop {
        // It delivers on the thread that calls, which is the main thread.
        rig.system.receive(&keyboard, &[note_on(60)]);
        if let Ok(is_refused) = results.try_recv() {
            break is_refused;
        }
        assert!(start.elapsed() < HANG_GUARD, "it is not tried");
        thread::yield_now();
    };
    assert!(is_refused);
    assert_eq!(rig.system.published(), []);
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
    in_call(&mut || port = ports.publish(main_thread(), &endpoint(), |_| {}).ok());
    in_call(&mut || {
        port.take()
            .expect("it was published")
            .close()
            .expect("closed")
    });
}
