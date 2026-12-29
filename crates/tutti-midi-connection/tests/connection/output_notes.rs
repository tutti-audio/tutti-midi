//! The ends of notes and pedals that an output sends itself.

use std::sync::mpsc::{self, Receiver, TrySendError};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::tutti_ump::discovery::Protocols;
use tutti_midi_connection::tutti_midi_os::tutti_ump::midi1::channel_voice;
use tutti_midi_connection::tutti_midi_os::tutti_ump::midi1::control_change::ControllerNumber;
use tutti_midi_connection::tutti_midi_os::tutti_ump::midi1::{MidiChannel, U7};
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_connection::tutti_midi_os::tutti_ump::{Message, Ump};
use tutti_midi_connection::tutti_midi_os::{Error, Port, PortDirection};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{OutputConfig, OutputConnection, OutputEvent, Ports};

use crate::system::{FaultySystem, port};
use crate::{
    HANG_GUARD, assert_silent, damper, midi2_note, note, note_end, other_note, other_note_end,
    reserved_midi2, wait_until,
};

/// The system with one synthesizer, and an open connection to it.
struct Rig {
    system: FaultySystem,
    ports: Ports,
    piano: Port,
    connection: OutputConnection,
    events: Receiver<OutputEvent>,
}

fn piano() -> Port {
    port(1, "Piano", PortDirection::Output)
}

fn connect(ports: &Ports, port: &Port) -> (OutputConnection, Receiver<OutputEvent>) {
    let (sender, events) = mpsc::channel();
    let config = OutputConfig::port(port);
    let connection = ports.connect_output(config, move |event| {
        // The test may be over.
        let _ = sender.send(event);
    });
    (connection, events)
}

#[track_caller]
fn next(events: &Receiver<OutputEvent>) -> OutputEvent {
    events.recv_timeout(HANG_GUARD).expect("an event comes")
}

impl Rig {
    fn new() -> Self {
        let system = FaultySystem::default();
        let ports = system.open();
        let piano = piano();
        system.list(std::slice::from_ref(&piano));
        let (connection, events) = connect(&ports, &piano);
        let event = next(&events);
        assert!(matches!(event, OutputEvent::Opened(_)), "{event:?}");
        Self {
            system,
            ports,
            piano,
            connection,
            events,
        }
    }

    #[track_caller]
    fn send(&self, packet: Ump) {
        self.connection.send_at(Instant::now(), &[packet]).unwrap();
    }

    fn delivered(&self) -> Vec<Ump> {
        self.system.delivered(&self.piano)
    }
}

#[test]
fn every_packet_passes_as_given_and_a_note_without_an_end_gets_one() {
    let rig = Rig::new();
    // One key struck twice and let go once, and an end of a note that was never started.
    let sent = [note(), note(), note_end(), other_note_end()];
    for packet in sent {
        rig.send(packet);
    }
    assert_eq!(rig.delivered(), sent);

    rig.connection.release();
    assert_eq!(rig.delivered()[sent.len()..], [note_end()]);
}

#[test]
fn a_release_ends_each_note_and_lifts_the_damper_once() {
    let rig = Rig::new();
    let sent = [damper(true), note(), note()];
    for packet in sent {
        rig.send(packet);
    }
    rig.connection.release();
    rig.connection.release();
    assert_eq!(
        rig.delivered()[sent.len()..],
        [note_end(), note_end(), damper(false)]
    );
}

#[test]
fn ends_come_after_what_was_scheduled_and_nothing_sent_later_comes_before_them() {
    let rig = Rig::new();
    let ahead = Instant::now() + Duration::from_secs(60 * 60);
    rig.connection.send_at(ahead, &[note()]).unwrap();
    rig.connection.release();
    rig.send(other_note());
    let scheduled = rig.system.scheduled(&rig.piano);
    let packets: Vec<_> = scheduled.iter().map(|(_, packet)| *packet).collect();
    assert_eq!(packets, [note(), note_end(), other_note()]);
    let [on, end, later] = [scheduled[0].0, scheduled[1].0, scheduled[2].0];
    assert!(end >= on, "{end:?} {on:?}");
    assert!(later >= end, "{later:?} {end:?}");
}

#[test]
fn a_drop_ends_the_notes_and_the_port_is_closed_after_them() {
    let rig = Rig::new();
    rig.send(note());
    let Rig {
        system,
        piano,
        connection,
        ..
    } = rig;
    drop(connection);
    wait_until(|| system.count_open_outputs(&piano) == 0);
    assert_eq!(system.delivered(&piano), [note(), note_end()]);
}

#[test]
fn a_port_that_is_back_has_the_ends_before_the_app_is_told() {
    let rig = Rig::new();
    rig.send(note());
    rig.system.list(&[]);
    let event = next(&rig.events);
    assert!(matches!(event, OutputEvent::Closed { .. }), "{event:?}");
    let event = next(&rig.events);
    assert!(matches!(event, OutputEvent::Missing), "{event:?}");
    // The port is gone, so there is nothing to send them to yet.
    rig.connection.release();

    let piano = port(7, "Piano", PortDirection::Output);
    rig.system.list(std::slice::from_ref(&piano));
    let event = next(&rig.events);
    assert!(matches!(event, OutputEvent::Opened(_)), "{event:?}");
    assert_eq!(rig.system.delivered(&piano), [note_end()]);
}

#[test]
fn ends_that_a_port_refuses_arrive_with_no_further_call() {
    let rig = Rig::new();
    rig.send(note());
    rig.system.set_refusing_note_offs(&rig.piano, true);
    rig.connection.release();
    assert_eq!(rig.delivered(), [note()]);
    rig.system.set_refusing_note_offs(&rig.piano, false);
    wait_until(|| rig.delivered() == [note(), note_end()]);
    assert_eq!(rig.connection.losses().total(), 0);
}

#[test]
fn a_new_note_waits_behind_ends_that_wait() {
    let rig = Rig::new();
    rig.send(note());
    // It takes a Note On, but no Note Off.
    rig.system.set_refusing_note_offs(&rig.piano, true);
    rig.connection.release();
    let result = rig.connection.send_at(Instant::now(), &[other_note()]);
    let Err(TrySendError::Full(returned)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(returned, [other_note()]);
    assert_eq!(rig.delivered(), [note()]);

    rig.system.set_refusing_note_offs(&rig.piano, false);
    rig.send(other_note());
    assert_eq!(rig.delivered(), [note(), note_end(), other_note()]);
}

#[test]
fn a_refused_note_off_comes_back_and_is_sent_once() {
    let rig = Rig::new();
    rig.send(note());
    rig.system.set_refusing_note_offs(&rig.piano, true);
    let result = rig.connection.send_at(Instant::now(), &[note_end()]);
    let Err(TrySendError::Full(returned)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(returned, [note_end()]);
    rig.system.set_refusing_note_offs(&rig.piano, false);
    rig.send(note_end());

    let Rig {
        system,
        piano,
        connection,
        ..
    } = rig;
    drop(connection);
    wait_until(|| system.count_open_outputs(&piano) == 0);
    assert_eq!(system.delivered(&piano), [note(), note_end()]);
}

#[test]
fn a_dropped_connection_goes_on_offering_its_ends() {
    let rig = Rig::new();
    rig.send(note());
    rig.system.set_refusing_note_offs(&rig.piano, true);
    let Rig {
        system,
        piano,
        connection,
        ..
    } = rig;
    drop(connection);
    assert_eq!(system.delivered(&piano), [note()]);
    system.set_refusing_note_offs(&piano, false);
    wait_until(|| system.count_open_outputs(&piano) == 0);
    assert_eq!(system.delivered(&piano), [note(), note_end()]);
}

#[test]
fn a_dropped_connection_gives_up_on_a_port_that_goes_on_refusing() {
    let rig = Rig::new();
    rig.send(note());
    rig.system.set_refusing_note_offs(&rig.piano, true);
    let Rig {
        system,
        piano,
        connection,
        ..
    } = rig;
    drop(connection);
    wait_until(|| system.count_open_outputs(&piano) == 0);
    assert_eq!(system.delivered(&piano), [note()]);
}

#[test]
fn dropping_everything_offers_refused_ends_before_the_ports_are_closed() {
    let rig = Rig::new();
    rig.send(note());
    // The release of the drop, and the first tries after it.
    rig.system.refuse_note_offs(3);
    let Rig {
        system,
        ports,
        piano,
        connection,
        ..
    } = rig;
    drop((connection, ports));
    assert_eq!(system.delivered(&piano), [note(), note_end()]);
}

#[test]
fn more_notes_than_can_be_ended_are_refused_before_anything_is_sent() {
    let rig = Rig::new();
    let most = vec![note(); 1024];
    let too_many = vec![note(); 1025];
    let result = rig.connection.send_at(Instant::now(), &too_many);
    assert!(matches!(result, Err(TrySendError::Full(_))), "{result:?}");
    assert!(rig.delivered().is_empty());

    rig.connection.send_at(Instant::now(), &most).unwrap();
    let result = rig.connection.send_at(Instant::now(), &[other_note()]);
    assert!(matches!(result, Err(TrySendError::Full(_))), "{result:?}");
    // What starts no note still passes, and an end makes room.
    rig.send(note_end());
    rig.send(other_note());
    assert_eq!(rig.delivered().len(), 1026);
}

#[test]
fn what_the_port_does_not_take_is_counted_and_gets_no_end() {
    let rig = Rig::new();
    rig.send(reserved_midi2());
    rig.connection.release();
    assert!(rig.delivered().is_empty());
    assert_eq!(rig.connection.losses().total(), 1);
}

#[test]
fn a_function_that_panics_has_its_notes_ended() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = piano();
    let own: Arc<OnceLock<Weak<OutputConnection>>> = Arc::default();
    let own_in_function = Arc::clone(&own);
    let config = OutputConfig::port(&piano);
    let connection = Arc::new(ports.connect_output(config, move |_| {
        let connection = own_in_function.wait().upgrade().expect("it is there");
        connection.send_at(Instant::now(), &[note()]).unwrap();
        panic!("a mistake of the app");
    }));
    own.set(Arc::downgrade(&connection)).unwrap();
    system.list(std::slice::from_ref(&piano));
    wait_until(|| matches!(connection.error(), Some(Error::Panicked)));
    wait_until(|| system.delivered(&piano) == [note(), note_end()]);
}

#[test]
fn ends_given_up_because_the_system_failed_are_counted() {
    let rig = Rig::new();
    rig.send(note());
    rig.system.fail(Error::ResourceBusy);
    let event = next(&rig.events);
    assert!(matches!(event, OutputEvent::Closed { .. }), "{event:?}");
    let event = next(&rig.events);
    assert!(matches!(event, OutputEvent::Ended(_)), "{event:?}");
    wait_until(|| rig.connection.losses().total() == 1);
    assert_eq!(rig.delivered(), [note()]);
}

/// All Notes Off (CC 123) on the channel of [`note`].
fn all_notes_off() -> Ump {
    let number = ControllerNumber::new(123).expect("a controller");
    let voice = channel_voice::Message::control_change(number, U7::MIN);
    Ump::from(Message::midi1(MidiChannel::MIN, voice))
}

#[test]
fn the_places_of_notes_that_were_silenced_go_to_new_ones() {
    let rig = Rig::new();
    rig.connection
        .send_at(Instant::now(), &vec![note(); 1024])
        .unwrap();
    rig.send(all_notes_off());
    rig.send(other_note());
}

#[test]
fn a_pedal_that_is_down_takes_no_place_of_a_note() {
    let rig = Rig::new();
    rig.send(damper(true));
    rig.connection
        .send_at(Instant::now(), &vec![note(); 1024])
        .unwrap();
    let result = rig.connection.send_at(Instant::now(), &[other_note()]);
    assert!(matches!(result, Err(TrySendError::Full(_))), "{result:?}");
}

/// The first eight digits of each packet's first word, without the velocity.
fn without_velocity(packets: &[Ump]) -> Vec<u32> {
    let words = packets.iter().map(|packet| packet.words()[0]);
    words.map(|word| word & 0xFFFF_FF00).collect()
}

#[track_caller]
fn next_opened(events: &Receiver<OutputEvent>) {
    while !matches!(next(events), OutputEvent::Opened(_)) {}
}

#[test]
fn ends_go_out_in_the_protocol_that_the_port_speaks_now() {
    // A MIDI 2.0 Note On, and a MIDI 1.0 one, and the Note Off of each in the other protocol.
    let cases = [
        (Protocol::Midi2, midi2_note(), Protocol::Midi1, 0x2080_3C00),
        (Protocol::Midi1, note(), Protocol::Midi2, 0x4080_3C00),
    ];
    for (first, on, then, off) in cases {
        let system = FaultySystem::default();
        let ports = system.open();
        let speaks = |protocol| {
            piano()
                .with_protocols(Protocols::Both)
                .with_protocol(protocol)
        };
        system.list(&[speaks(first)]);
        let (connection, events) = connect(&ports, &piano());
        next_opened(&events);
        connection.send_at(Instant::now(), &[on]).unwrap();
        system.list(&[speaks(then)]);
        next_opened(&events);
        let delivered = system.delivered(&piano());
        assert_eq!(without_velocity(&delivered[1..]), [off], "{first:?}");
        assert_eq!(connection.losses().total(), 0);
    }
}

/// A synthesizer with two notes on, whose port refuses a Note Off.
fn refusing_rig() -> Rig {
    let rig = Rig::new();
    rig.send(note());
    rig.send(other_note());
    rig.system.set_refusing_note_offs(&rig.piano, true);
    rig
}

#[test]
fn a_note_off_that_is_given_up_ends_its_note_and_no_other() {
    let rig = refusing_rig();
    let result = rig.connection.send_at(Instant::now(), &[note_end()]);
    let Err(TrySendError::Full(refused)) = result else {
        panic!("{result:?}");
    };
    rig.connection.give_up(&refused);
    // It waits, and goes before anything else.
    let result = rig.connection.send_at(Instant::now(), &[note()]);
    assert!(matches!(result, Err(TrySendError::Full(_))), "{result:?}");
    assert_eq!(rig.delivered(), [note(), other_note()]);

    rig.system.set_refusing_note_offs(&rig.piano, false);
    wait_until(|| rig.delivered() == [note(), other_note(), note_end()]);
    assert_eq!(rig.connection.losses().total(), 0);
    // The other one is still known to be on.
    rig.connection.release();
    let all = [note(), other_note(), note_end(), other_note_end()];
    assert_eq!(rig.delivered(), all);
}

#[test]
fn an_end_that_is_given_up_is_offered_again_without_another_call() {
    let rig = refusing_rig();
    // Nothing comes, so the thread of `Ports` is past what opened the port, and waits.
    assert_silent(&rig.events);
    rig.connection.give_up(&[note_end()]);
    rig.system.set_refusing_note_offs(&rig.piano, false);
    // Nothing is called on the connection: its thread was told to offer the end again.
    wait_until(|| rig.delivered() == [note(), other_note(), note_end()]);
}

#[test]
fn what_is_given_up_is_ended_at_once_if_the_port_takes_it() {
    let rig = Rig::new();
    rig.send(note());
    rig.send(other_note());
    rig.connection.give_up(&[all_notes_off()]);
    let all = [note(), other_note(), note_end(), other_note_end()];
    assert_eq!(rig.delivered(), all);
}

#[test]
fn a_pedal_lift_that_is_given_up_lifts_the_pedal_and_ends_no_note() {
    let rig = Rig::new();
    rig.send(damper(true));
    rig.send(note());
    rig.connection.give_up(&[damper(false)]);
    assert_eq!(rig.delivered(), [damper(true), note(), damper(false)]);
}

#[test]
fn packets_that_end_nothing_are_given_up_without_a_trace_but_the_count() {
    let rig = Rig::new();
    rig.send(note());
    // A note that was never sent with its end, and the end of a note that is not on.
    rig.connection
        .give_up(&[note(), note_end(), other_note_end(), damper(false)]);
    assert_eq!(rig.delivered(), [note()]);
    assert_eq!(rig.connection.losses().total(), 4);
    // The note that was sent before them is still on.
    rig.connection.release();
    assert_eq!(rig.delivered(), [note(), note_end()]);
}

#[test]
fn an_end_that_is_given_up_waits_for_a_port_that_is_gone() {
    let rig = Rig::new();
    rig.send(note());
    rig.system.list(&[]);
    wait_until(|| rig.connection.open_port().is_none());
    rig.connection.give_up(&[note_end()]);
    rig.system.list(std::slice::from_ref(&rig.piano));
    wait_until(|| rig.delivered() == [note(), note_end()]);
}
