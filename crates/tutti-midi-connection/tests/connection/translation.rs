//! What an output sends to a port that speaks the other version of MIDI than what it is given.
//!
//! The words expected are those of M2-104: section 7.3 and 7.4 for the messages, Appendix D for
//! what one version's message is in the other.

use std::sync::mpsc::{self, Receiver, TrySendError};
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::tutti_ump::Ump;
use tutti_midi_connection::tutti_midi_os::tutti_ump::discovery::Protocols;
use tutti_midi_connection::tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_connection::tutti_midi_os::{Port, PortDirection};
use tutti_midi_connection::web_time::Instant;
use tutti_midi_connection::{OutputConfig, OutputConnection, OutputEvent, Ports};

use crate::system::{FaultySystem, port};
use crate::{HANG_GUARD, wait_until};

/// A bend of key 60 alone, which MIDI 1.0 has no message for.
fn per_note_bend() -> Ump {
    words(0x4060_3C00, 0x8000_0000)
}

fn words(first: u32, second: u32) -> Ump {
    Ump::masked([first, second, 0, 0])
}

/// A MIDI 1.0 message of one word.
fn midi1(word: u32) -> Ump {
    words(word, 0)
}

/// MIDI 2.0: a Note On of key 62 with velocity 0xC000, and its Note Off.
fn midi2_on() -> Ump {
    words(0x4090_3E00, 0xC000_0000)
}

fn midi2_off() -> Ump {
    words(0x4080_3E00, 0x8000_0000)
}

/// What those two are in MIDI 1.0.
const MIDI1_ON: u32 = 0x2090_3E60;
const MIDI1_OFF: u32 = 0x2080_3E40;

fn piano(protocol: Protocol) -> Port {
    port(1, "Piano", PortDirection::Output)
        .with_protocols(Protocols::Both)
        .with_protocol(protocol)
}

struct Rig {
    system: FaultySystem,
    piano: Port,
    connection: OutputConnection,
    events: Receiver<OutputEvent>,
    _ports: Ports,
}

impl Rig {
    fn new(protocol: Protocol) -> Self {
        let system = FaultySystem::default();
        let ports = system.open();
        let piano = piano(protocol);
        system.list(std::slice::from_ref(&piano));
        let (sender, events) = mpsc::channel();
        let connection = ports.connect_output(OutputConfig::port(&piano), move |event| {
            // The test may be over.
            let _ = sender.send(event);
        });
        let rig = Self {
            system,
            piano,
            connection,
            events,
            _ports: ports,
        };
        rig.wait_until_opened();
        rig
    }

    #[track_caller]
    fn wait_until_opened(&self) {
        let next = || {
            self.events
                .recv_timeout(HANG_GUARD)
                .expect("an event comes")
        };
        while !matches!(next(), OutputEvent::Opened(_)) {}
    }

    #[track_caller]
    fn send(&self, packets: &[Ump]) {
        self.connection.send_at(Instant::now(), packets).unwrap();
    }

    fn delivered(&self) -> Vec<Ump> {
        self.system.delivered(&self.piano)
    }

    fn refused(&self) -> u64 {
        self.connection.losses().refused
    }
}

#[test]
fn a_midi_2_note_arrives_at_a_midi_1_port_and_its_note_off_ends_it() {
    let rig = Rig::new(Protocol::Midi1);
    rig.send(&[midi2_on()]);
    assert_eq!(rig.delivered(), [midi1(MIDI1_ON)]);
    rig.send(&[midi2_off()]);
    rig.connection.release();
    assert_eq!(rig.delivered(), [midi1(MIDI1_ON), midi1(MIDI1_OFF)]);
    assert_eq!(rig.connection.losses().total(), 0);
}

#[test]
fn one_midi_2_message_is_all_its_midi_1_messages_in_its_place_at_its_time() {
    let rig = Rig::new(Protocol::Midi1);
    // Program 9 of bank 3/4, and 12 semitones of pitch bend range (registered controller 0/0).
    let program = words(0x40C0_0001, 0x0900_0304);
    let range = words(0x4020_0000, 12 << 25);
    let around = [midi1(0x2090_3C64), midi1(0x2080_3C40)];
    let later = Instant::now() + Duration::from_secs(60 * 60);
    let given = [around[0], program, range, around[1]];
    rig.connection.send_at(later, &given).unwrap();
    let sent = rig.system.scheduled(&rig.piano);
    let (times, packets): (Vec<_>, Vec<_>) = sent.into_iter().unzip();
    let expected = [
        0x2090_3C64,
        // CC 0, CC 32 and the Program Change (D.2.2).
        0x20B0_0003,
        0x20B0_2004,
        0x20C0_0900,
        // CC 101, 100, 6 and 38 (D.2.3).
        0x20B0_6500,
        0x20B0_6400,
        0x20B0_060C,
        0x20B0_2600,
        0x2080_3C40,
    ];
    assert_eq!(packets, expected.map(midi1));
    assert!(times.iter().all(|&time| time == times[0]), "{times:?}");
}

#[test]
fn what_midi_1_has_no_message_for_is_left_out_and_counted_once_the_call_is_taken() {
    let rig = Rig::new(Protocol::Midi1);
    let given = [per_note_bend(), midi2_on()];
    rig.system.set_full(&rig.piano, true);
    let result = rig.connection.send_at(Instant::now(), &given);
    let Err(TrySendError::Full(returned)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(returned, given);
    assert_eq!(rig.refused(), 0);
    rig.system.set_full(&rig.piano, false);
    rig.send(&given);
    assert_eq!(rig.delivered(), [midi1(MIDI1_ON)]);
    assert_eq!(rig.refused(), 1);
}

/// MIDI 1.0 on the first channel.
const BANK_MSB_3: u32 = 0x20B0_0003;
const BANK_LSB_4: u32 = 0x20B0_2004;
const PROGRAM_9: u32 = 0x20C0_0900;
const RPN_MSB_0: u32 = 0x20B0_6500;
const RPN_LSB_0: u32 = 0x20B0_6400;
const DATA_12: u32 = 0x20B0_060C;
const DATA_2: u32 = 0x20B0_0602;
const SYSTEM_RESET: u32 = 0x10FF_0000;

/// What program 9 is in MIDI 2.0 with no bank, and with bank `msb`/`lsb`.
fn program(bank: Option<(u32, u32)>) -> Ump {
    let (flag, bank) = bank.map_or((0, 0), |(msb, lsb)| (1, (msb << 8) | lsb));
    words(0x40C0_0000 | flag, 0x0900_0000 | bank)
}

/// 12 semitones of pitch bend range in MIDI 2.0.
fn bend_range() -> Ump {
    words(0x4020_0000, 12 << 25)
}

#[test]
fn midi_1_messages_to_a_midi_2_port_make_one_message_together() {
    let rig = Rig::new(Protocol::Midi2);
    rig.send(&[midi1(0x2090_3C64)]);
    rig.send(&[midi1(BANK_MSB_3), midi1(BANK_LSB_4), midi1(PROGRAM_9)]);
    rig.send(&[midi1(RPN_MSB_0), midi1(RPN_LSB_0), midi1(DATA_12)]);
    let delivered = rig.delivered();
    // Velocity 100 scaled up by Min-Center-Max (D.1.3).
    assert_eq!(delivered[0], words(0x4090_3C00, 0xC924_0000));
    assert_eq!(delivered[1..], [program(Some((3, 4))), bend_range()]);
    assert_eq!(rig.connection.losses().total(), 0);
}

#[test]
fn a_refused_call_gives_back_what_was_given_and_leaves_no_selection_behind() {
    let rig = Rig::new(Protocol::Midi2);
    // Sent twice, each of the two selections would change what comes before it.
    let given = [
        PROGRAM_9, DATA_2, RPN_MSB_0, RPN_LSB_0, DATA_12, BANK_MSB_3, PROGRAM_9,
    ]
    .map(midi1);
    rig.system.set_full(&rig.piano, true);
    let result = rig.connection.send_at(Instant::now(), &given);
    let Err(TrySendError::Full(returned)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(returned, given);
    rig.system.set_full(&rig.piano, false);
    rig.send(&given);
    let expected = [program(None), bend_range(), program(Some((3, 0)))];
    assert_eq!(rig.delivered(), expected);
}

#[test]
fn a_call_with_more_notes_than_there_is_room_for_leaves_no_selection_behind() {
    let rig = Rig::new(Protocol::Midi2);
    let note = midi1(0x2090_3C64);
    rig.send(&vec![note; 1024]);
    let given = [midi1(BANK_MSB_3), note];
    let result = rig.connection.send_at(Instant::now(), &given);
    let Err(TrySendError::Full(returned)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(returned, given);
    rig.send(&[midi1(PROGRAM_9)]);
    assert_eq!(rig.delivered().last(), Some(&program(None)));
}

#[test]
fn a_system_reset_forgets_what_was_selected_once_the_port_has_it() {
    let rig = Rig::new(Protocol::Midi2);
    rig.send(&[midi1(BANK_MSB_3)]);
    rig.system.set_full(&rig.piano, true);
    let refused = rig
        .connection
        .send_at(Instant::now(), &[midi1(SYSTEM_RESET)]);
    assert!(matches!(refused, Err(TrySendError::Full(_))), "{refused:?}");
    rig.system.set_full(&rig.piano, false);
    rig.send(&[midi1(PROGRAM_9)]);
    rig.send(&[midi1(SYSTEM_RESET)]);
    rig.send(&[midi1(PROGRAM_9)]);
    let expected = [program(Some((3, 0))), midi1(SYSTEM_RESET), program(None)];
    assert_eq!(rig.delivered(), expected);
}

/// Both resets drop a Data Entry LSB whose MSB has not come (RP-015; MIDI 1.0, System Reset).
#[test]
fn a_data_entry_that_a_reset_drops_is_counted_once_the_port_has_the_reset() {
    let data_lsb = 0x20B0_2632;
    let reset_all_controllers = 0x20B0_7900;
    for reset in [reset_all_controllers, SYSTEM_RESET] {
        let rig = Rig::new(Protocol::Midi2);
        rig.send(&[RPN_MSB_0, RPN_LSB_0, data_lsb].map(midi1));
        assert_eq!(rig.connection.losses().total(), 0);
        rig.system.set_full(&rig.piano, true);
        let refused = rig.connection.send_at(Instant::now(), &[midi1(reset)]);
        assert!(matches!(refused, Err(TrySendError::Full(_))), "{refused:?}");
        assert_eq!(rig.connection.losses().total(), 0);
        rig.system.set_full(&rig.piano, false);
        rig.send(&[midi1(reset)]);
        assert_eq!(rig.connection.losses().lost, 1, "{reset:#x}");
    }
}

#[test]
fn a_port_that_is_opened_again_has_forgotten_what_was_selected() {
    let rig = Rig::new(Protocol::Midi2);
    rig.send(&[midi1(BANK_MSB_3), midi1(PROGRAM_9)]);
    rig.connection.reopen();
    rig.wait_until_opened();
    rig.send(&[midi1(PROGRAM_9)]);
    assert_eq!(rig.delivered(), [program(Some((3, 0))), program(None)]);
}

#[test]
fn a_port_that_is_back_with_the_other_version_gets_ends_and_notes_in_that() {
    // A note in the other version than the port speaks, and what arrives of it; then, after the
    // port speaks the other one, its end, and a new note, given in the other version again.
    let cases = [
        (
            (Protocol::Midi1, midi2_on(), midi1(MIDI1_ON)),
            Protocol::Midi2,
            // The end is that of the MIDI 1.0 note that was sent.
            words(0x4080_3E00, 0x8000_0000),
            (midi1(0x2090_3C64), words(0x4090_3C00, 0xC924_0000)),
        ),
        (
            (
                Protocol::Midi2,
                midi1(0x2090_3C64),
                words(0x4090_3C00, 0xC924_0000),
            ),
            Protocol::Midi1,
            midi1(0x2080_3C40),
            (midi2_on(), midi1(MIDI1_ON)),
        ),
    ];
    for ((first, on, sent), then, end, (new_on, new_sent)) in cases {
        let rig = Rig::new(first);
        rig.send(&[on]);
        rig.system.list(&[piano(then)]);
        rig.wait_until_opened();
        rig.send(&[new_on]);
        assert_eq!(rig.delivered(), [sent, end, new_sent], "{first:?}");
        assert_eq!(rig.connection.losses().total(), 0);
    }
}

#[test]
fn a_note_off_that_is_given_up_as_it_was_given_ends_the_note_that_sounds() {
    let cases = [
        (
            Protocol::Midi1,
            midi2_on(),
            midi2_off(),
            [midi1(MIDI1_ON), midi1(MIDI1_OFF)],
        ),
        (
            Protocol::Midi2,
            midi1(0x2090_3C64),
            midi1(0x2080_3C40),
            [
                words(0x4090_3C00, 0xC924_0000),
                words(0x4080_3C00, 0x8000_0000),
            ],
        ),
    ];
    for (protocol, on, off, expected) in cases {
        let rig = Rig::new(protocol);
        rig.send(&[on]);
        rig.system.set_refusing_note_offs(&rig.piano, true);
        let result = rig.connection.send_at(Instant::now(), &[off]);
        let Err(TrySendError::Full(refused)) = result else {
            panic!("{result:?}");
        };
        assert_eq!(refused, [off]);
        rig.connection.give_up(&refused);
        rig.system.set_refusing_note_offs(&rig.piano, false);
        wait_until(|| rig.delivered() == expected);
        rig.connection.release();
        assert_eq!(rig.delivered(), expected);
        assert_eq!(rig.connection.losses().total(), 0);
    }
}

#[test]
fn dropping_the_connection_ends_notes_that_were_translated() {
    let cases = [
        (
            Protocol::Midi1,
            midi2_on(),
            [midi1(MIDI1_ON), midi1(MIDI1_OFF)],
        ),
        (
            Protocol::Midi2,
            midi1(0x2090_3C64),
            [
                words(0x4090_3C00, 0xC924_0000),
                words(0x4080_3C00, 0x8000_0000),
            ],
        ),
    ];
    for (protocol, on, expected) in cases {
        let Rig {
            system,
            piano,
            connection,
            _ports,
            ..
        } = Rig::new(protocol);
        connection.send_at(Instant::now(), &[on]).unwrap();
        drop(connection);
        wait_until(|| system.count_open_outputs(&piano) == 0);
        assert_eq!(system.delivered(&piano), expected, "{protocol:?}");
    }
}
