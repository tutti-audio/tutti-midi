//! What a legacy (MIDI 1.0 byte event) receiver reads of what is sent through this crate. The
//! expected values are M2-104's: a MIDI 1.0 Protocol message is its bytes, and a MIDI 2.0
//! Protocol message is its Default Translation (Appendix D.2).

use tutti_alsa::{Address, Client as Peer, LegacyEvent};
use tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::midi1::channel_voice::{Message as Voice, NoteNumber};
use tutti_midi_os::tutti_ump::midi1::control_change::ControllerNumber;
use tutti_midi_os::tutti_ump::midi1::system::{self, Common, RealTime};
use tutti_midi_os::tutti_ump::midi1::{MidiChannel, U7, U14};
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::{Error, VirtualEndpoint};

use crate::support::{Device, Rig, endpoint_named, midi2_note_on, sink, unique, wait_input};

/// A legacy event without its route and time.
#[derive(Debug, PartialEq, Eq)]
enum Received {
    Voice(Voice),
    /// ALSA's one event for a controller's MSB and, 32 numbers up, its LSB
    /// (`SND_SEQ_EVENT_CONTROL14`): on a byte stream, those two Control Changes in that order.
    Control14(ControllerNumber, U14),
    System(system::Message),
    SysEx(Vec<u8>),
}

/// The next message `peer` reads, on the first channel where it has one. The notices of its own
/// subscriptions pass by.
fn next_received(peer: &Peer) -> Received {
    loop {
        let (channel, received) = match peer.read_legacy_event().expect("a read") {
            Some(LegacyEvent::ChannelVoice {
                channel, message, ..
            }) => (Some(channel), Received::Voice(message)),
            Some(LegacyEvent::Control14 {
                channel,
                controller,
                value,
                ..
            }) => (Some(channel), Received::Control14(controller, value)),
            Some(LegacyEvent::System { message, .. }) => (None, Received::System(message)),
            Some(LegacyEvent::SysEx { bytes, .. }) => (None, Received::SysEx(bytes)),
            Some(LegacyEvent::Notification { .. }) => continue,
            Some(other) => panic!("unexpected {other:?}"),
            None => {
                assert!(wait_input(peer), "no event reached the legacy peer");
                continue;
            }
        };
        assert!(channel.is_none_or(|channel| channel == MidiChannel::MIN));
        return received;
    }
}

/// The bytes of one System Exclusive message, which may come in several events (one a packet):
/// read until the one that ends with `0xF7`.
fn next_sysex(peer: &Peer) -> Vec<u8> {
    let mut bytes = Vec::new();
    while bytes.last() != Some(&0xF7) {
        match next_received(peer) {
            Received::SysEx(part) => bytes.extend(part),
            other => panic!("{other:?} inside a System Exclusive message"),
        }
    }
    bytes
}

fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

fn u14(value: u16) -> U14 {
    U14::new(value).unwrap()
}

fn note_on(velocity: u8) -> Received {
    Received::Voice(Voice::NoteOn {
        note: NoteNumber::new(60).unwrap(),
        velocity: u7(velocity),
    })
}

fn control(controller: u8, value: u8) -> Received {
    Received::Voice(Voice::ControlChange {
        controller: ControllerNumber::new(controller).unwrap(),
        value: u7(value),
    })
}

fn program(number: u8) -> Received {
    Received::Voice(Voice::ProgramChange(u7(number)))
}

fn bend(value: u16) -> Received {
    Received::Voice(Voice::PitchBend(u14(value)))
}

/// Song Position Pointer at beat `0x10 << 7 | 0x64` (LSB first on the wire) and Start, as UMP
/// System messages (M2-104 section 7.6).
fn system_packets() -> [Ump; 2] {
    [
        Ump::masked([0x10F2_6410, 0, 0, 0]),
        Ump::masked([0x10FA_0000, 0, 0, 0]),
    ]
}

fn system_messages() -> [Received; 2] {
    [
        Received::System(system::Message::Common(Common::SongPositionPointer(u14(
            (0x10 << 7) | 0x64,
        )))),
        Received::System(system::Message::RealTime(RealTime::Start)),
    ]
}

/// One System Exclusive message of fourteen data bytes, `7D 01 .. 0D`, as the three SysEx7
/// packets it takes (M2-104 section 7.7: Start, Continue, End).
fn sysex_packets() -> [Ump; 3] {
    [
        Ump::masked([0x3016_7D01, 0x0203_0405, 0, 0]),
        Ump::masked([0x3026_0607, 0x0809_0A0B, 0, 0]),
        Ump::masked([0x3032_0C0D, 0, 0, 0]),
    ]
}

/// The same message as MIDI 1.0 bytes (M2-104 Appendix D.2.7).
fn sysex_bytes() -> Vec<u8> {
    let mut bytes = vec![0xF0, 0x7D];
    bytes.extend(0x01..=0x0D);
    bytes.push(0xF7);
    bytes
}

/// A legacy port is listed in MIDI 1.0, so an output to it takes MIDI 1.0 Protocol packets, and
/// each arrives as the message of its bytes: a Bank Select and Program Change as the three
/// messages they are, and a System Exclusive message of three packets as its bytes. A MIDI 2.0
/// packet is refused by name.
#[test]
fn what_an_output_sends_a_legacy_receiver_reads() {
    let _slot = crate::support::slot();
    let rig = Rig::open("legacy");
    let device = Device::legacy("old", sink());
    let output = rig
        .client
        .open_output(&rig.listed(&device.listed_as()))
        .expect("an output");
    assert_eq!(output.protocol(), Some(Protocol::Midi1));
    assert!(matches!(
        output.send(&[midi2_note_on()]),
        Err(Error::NotInProtocol {
            index: 0,
            protocol: Protocol::Midi1
        })
    ));

    output
        .send(&[
            // Note On, key 60, velocity 100; Control Change 74 = 0x57.
            Ump::masked([0x2090_3C64, 0, 0, 0]),
            Ump::masked([0x20B0_4A57, 0, 0, 0]),
            // Pitch Bend 0x2BAE: LSB 0x2E, MSB 0x57.
            Ump::masked([0x20E0_2E57, 0, 0, 0]),
            // Bank Select MSB 5 and LSB 9, then Program Change 42.
            Ump::masked([0x20B0_0005, 0, 0, 0]),
            Ump::masked([0x20B0_2009, 0, 0, 0]),
            Ump::masked([0x20C0_2A00, 0, 0, 0]),
        ])
        .expect("a send");
    output.send(&system_packets()).expect("a send");
    output.send(&sysex_packets()).expect("a send");

    let peer = &device.client;
    for received in [
        note_on(100),
        control(74, 0x57),
        bend(0x2BAE),
        control(0, 5),
        control(32, 9),
        program(42),
    ] {
        assert_eq!(next_received(peer), received);
    }
    for received in system_messages() {
        assert_eq!(next_received(peer), received);
    }
    assert_eq!(next_sysex(peer), sysex_bytes());
}

/// A legacy receiver that reads a MIDI 2.0 virtual Endpoint, and the Endpoint.
fn legacy_reader_of_a_midi2_endpoint(rig: &Rig) -> (Device, VirtualEndpoint) {
    // SAFETY: the sequencer's Endpoint needs no main thread, and no other code of these tests
    // takes a main-thread token.
    let main = unsafe { MainThreadMarker::new_unchecked() };
    let published = rig
        .client
        .publish(main, &endpoint_named(&unique("source"), Protocol::Midi2))
        .expect("an Endpoint");
    let device = Device::legacy("old", sink());
    let source = Address::try_from(u64::from(published.port())).expect("an address");
    device
        .client
        .connect_from(device.port, source)
        .expect("a subscription to the Endpoint");
    (device, published)
}

/// MIDI 2.0 Channel Voice messages reach a legacy receiver by the Default Translation
/// (M2-104 Appendix D.2): data is shifted down to the MIDI 1.0 width (D.1.4); a Note On whose
/// velocity would become 0, a Note Off in MIDI 1.0, has velocity 1 (D.2.1); and a Program Change
/// with a bank is Bank Select MSB, LSB and Program Change in that order, one with no bank the
/// Program Change alone (D.2.4).
#[test]
fn what_a_midi2_endpoint_sends_a_legacy_receiver_is_translated() {
    let _slot = crate::support::slot();
    let rig = Rig::open("legacy");
    let (device, published) = legacy_reader_of_a_midi2_endpoint(&rig);
    published
        .send(&[
            // Note On, velocity 0xC000 -> 0x60; velocity 0x0001 -> 0, so 1.
            Ump::masked([0x4090_3C00, 0xC000_0000, 0, 0]),
            Ump::masked([0x4090_3C00, 0x0001_0000, 0, 0]),
            // Control Change 74, 0xAEBA_0000 -> 0x57.
            Ump::masked([0x40B0_4A00, 0xAEBA_0000, 0, 0]),
            // Pitch Bend, 0xAEBA_0000 -> 0x2BAE; the maximum -> 0x3FFF.
            Ump::masked([0x40E0_0000, 0xAEBA_0000, 0, 0]),
            Ump::masked([0x40E0_0000, 0xFFFF_FFFF, 0, 0]),
            // Program Change 42 with Bank Valid: MSB 5, LSB 9.
            Ump::masked([0x40C0_0001, 0x2A00_0509, 0, 0]),
            // Program Change 7, no bank.
            Ump::masked([0x40C0_0000, 0x0700_0000, 0, 0]),
        ])
        .expect("a send");

    let peer = &device.client;
    for received in [
        note_on(0x60),
        note_on(1),
        control(74, 0x57),
        bend(0x2BAE),
        bend(0x3FFF),
        // Controllers 0 and 32 as ALSA's one 14 bit event: 5 the MSB, 9 the LSB.
        Received::Control14(ControllerNumber::new(0).unwrap(), u14((5 << 7) | 9)),
        program(42),
        program(7),
    ] {
        assert_eq!(next_received(peer), received);
    }
}

/// System messages and a System Exclusive message of several packets reach a legacy receiver of a
/// MIDI 2.0 virtual Endpoint as their bytes (M2-104 Appendix D.2.6 and D.2.7).
#[test]
fn a_midi2_endpoints_system_and_sysex_reach_a_legacy_receiver() {
    let _slot = crate::support::slot();
    let rig = Rig::open("legacy");
    let (device, published) = legacy_reader_of_a_midi2_endpoint(&rig);
    published.send(&system_packets()).expect("a send");
    published.send(&sysex_packets()).expect("a send");

    let peer = &device.client;
    for received in system_messages() {
        assert_eq!(next_received(peer), received);
    }
    assert_eq!(next_sysex(peer), sysex_bytes());
}
