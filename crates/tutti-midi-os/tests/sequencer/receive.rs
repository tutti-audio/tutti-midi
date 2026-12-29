//! Receiving: what a peer sends arrives as UMP, with the time it arrived.

use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::midi1::channel_voice::{Message as Voice, NoteNumber};
use tutti_midi_os::tutti_ump::midi1::system::{self, Common, RealTime};
use tutti_midi_os::tutti_ump::midi1::{MidiChannel, U7, U14};
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::{Arrival, Input};

use crate::support::{Device, Rig, clients_named, endpoint_peer, sink, source, unique};

/// Reads `count` arrivals, waiting for the hook between reads.
fn arrivals(rig: &Rig, input: &Input, count: usize) -> Vec<Arrival> {
    let mut received = Vec::new();
    while received.len() < count {
        match input.next_event() {
            Some(arrival) => received.push(arrival),
            None => rig.wait(),
        }
    }
    received
}

/// A legacy peer's Note On arrives as the MIDI 1.0 Channel Voice packet of M2-104 section 7.3
/// (`0x2090_3C64`), not converted to MIDI 2.0, and its time is never after the read.
#[test]
fn a_legacy_peers_note_arrives_as_midi1_ump() {
    let _slot = crate::support::slot();
    let rig = Rig::open("receive");
    let device = Device::legacy("device", source());
    let port = rig.listed(&device.listed_as());
    let input = rig.client.open_input(&port).expect("an input");
    assert_eq!(input.protocol(), Some(Protocol::Midi1));
    assert_eq!(input.port(), port.id);
    assert!(input.next_event().is_none(), "next_event never waits");

    let note_on = Voice::note_on(NoteNumber::new(60).unwrap(), U7::new(100).unwrap());
    device
        .client
        .send_channel_voice(device.port, MidiChannel::MIN, &note_on)
        .expect("a send");
    let [arrival] = arrivals(&rig, &input, 1)[..] else {
        unreachable!()
    };
    let read = rig.client.now();
    assert_eq!(arrival.ump.words(), [0x2090_3C64]);
    assert!(
        arrival.arrived_at <= read,
        "an arrival is never after the read"
    );
}

/// A legacy peer's system messages arrive as UMP System messages, their data bytes as sent
/// (M2-104 section 7.6 and Appendix D.3.7).
#[test]
fn a_legacy_peers_system_messages_arrive_as_ump_system_messages() {
    let _slot = crate::support::slot();
    let rig = Rig::open("receive");
    let device = Device::legacy("device", source());
    let input = rig
        .client
        .open_input(&rig.listed(&device.listed_as()))
        .expect("an input");
    // Song Position Pointer at beat 0x10 << 7 | 0x64: LSB 0x64 first.
    let position = U14::new((0x10 << 7) | 0x64).unwrap();
    for message in [
        system::Message::Common(Common::SongPositionPointer(position)),
        system::Message::RealTime(RealTime::Start),
    ] {
        device
            .client
            .send_system(device.port, &message)
            .expect("a send");
    }
    let received = arrivals(&rig, &input, 2);
    assert_eq!(received[0].ump.words(), [0x10F2_6410]);
    assert_eq!(received[1].ump.words(), [0x10FA_0000]);
}

/// A legacy peer's System Exclusive message longer than one packet arrives as the SysEx7 packets
/// of M2-104 section 7.7, Start, Continue and End, without its `0xF0` and `0xF7` (Appendix
/// D.3.7).
#[test]
fn a_legacy_peers_long_sysex_arrives_as_sysex7_packets() {
    let _slot = crate::support::slot();
    let rig = Rig::open("receive");
    let device = Device::legacy("device", source());
    let input = rig
        .client
        .open_input(&rig.listed(&device.listed_as()))
        .expect("an input");
    let payload: Vec<U7> = std::iter::once(0x7D)
        .chain(0x01..=0x0D)
        .map(|byte| U7::new(byte).unwrap())
        .collect();
    device
        .client
        .send_sysex(device.port, &payload)
        .expect("a send");
    let received = arrivals(&rig, &input, 3);
    assert_eq!(received[0].ump.words(), [0x3016_7D01, 0x0203_0405]);
    assert_eq!(received[1].ump.words(), [0x3026_0607, 0x0809_0A0B]);
    assert_eq!(received[2].ump.words(), [0x3032_0C0D, 0x0000_0000]);
}

/// Arrivals keep the order they came in, and their times never run backward.
#[test]
fn arrivals_are_in_order_and_their_times_do_not_run_backward() {
    let _slot = crate::support::slot();
    let rig = Rig::open("order");
    let device = Device::legacy("device", source());
    let input = rig
        .client
        .open_input(&rig.listed(&device.listed_as()))
        .expect("an input");
    for key in 40..48 {
        let note = Voice::note_on(NoteNumber::new(key).unwrap(), U7::new(100).unwrap());
        device
            .client
            .send_channel_voice(device.port, MidiChannel::MIN, &note)
            .expect("a send");
    }
    let received = arrivals(&rig, &input, 8);
    let keys: Vec<u32> = received
        .iter()
        .map(|a| (a.ump.words()[0] >> 8) & 0x7F)
        .collect();
    assert_eq!(keys, (40..48).collect::<Vec<u32>>());
    assert!(
        received
            .windows(2)
            .all(|pair| pair[0].arrived_at <= pair[1].arrived_at)
    );
}

/// A UMP peer that has an Endpoint in MIDI 2.0 is opened as a MIDI 2.0 client: its four-word
/// packet arrives whole and unconverted.
#[test]
fn a_ump_peers_four_word_packet_arrives_whole() {
    let _slot = crate::support::slot();
    let rig = Rig::open("four");
    let peer = endpoint_peer("four", Protocol::Midi2);
    let source = rig.listed_where(|port| port.name == format!("{}: out", peer.name));
    assert_eq!(source.protocol, Some(Protocol::Midi2));
    let input = rig.client.open_input(&source).expect("an input");
    assert_eq!(input.protocol(), Some(Protocol::Midi2));
    // SysEx8 (M2-104 section 7.8): a message of the 128-bit Data type.
    let sysex8 = Ump::from_words(&[0x5008_0102, 0x0304_0506, 0x0708_090A, 0x0B0C_0D0E])
        .expect("a four-word packet");
    peer.client
        .send_to_subscribers(peer.out, &sysex8)
        .expect("a send");
    let [arrival] = arrivals(&rig, &input, 1)[..] else {
        unreachable!()
    };
    assert_eq!(arrival.ump, sysex8);
}

/// A MIDI 2.0 client that published no Endpoint record is heard as it plays: its Note On (Type 0x4)
/// arrives with its 16-bit velocity, not converted to MIDI 1.0's seven bits on the way.
#[test]
fn a_midi2_client_with_no_record_is_not_narrowed_to_midi1() {
    let _slot = crate::support::slot();
    let rig = Rig::open("wide");
    let device = Device::ump("wide-device", tutti_alsa::MidiVersion::Midi2, source());
    let input = rig
        .client
        .open_input(&rig.listed(&device.listed_as()))
        .expect("an input");
    let note = Ump::masked([0x4090_3C00, 0xC001_0000, 0, 0]);
    device
        .client
        .send_to_subscribers(device.port, &note)
        .expect("a send");
    assert_eq!(arrivals(&rig, &input, 1)[0].ump, note);
    assert_eq!(input.losses().lost, 0);
}

/// A port the sequencer reports in MIDI 1.0 (a UMP client that declared it) delivers every
/// message type the MIDI 1.0 Protocol uses (M2-104 sections 3.2 and 3.2.1.2): SysEx8 (Type 0x5)
/// arrives, and nothing is counted lost. Only Type 0x4 is not used there, which the kernel
/// converts away before it reaches this port.
#[test]
fn a_midi1_port_delivers_a_packet_the_midi1_protocol_uses() {
    use tutti_midi_os::tutti_ump::discovery::Protocols;

    let _slot = crate::support::slot();
    let rig = Rig::open("drop");
    let device = Device::ump("drop-device", tutti_alsa::MidiVersion::Midi1, source());
    let port = rig.listed(&device.listed_as());
    assert_eq!(port.protocols, Some(Protocols::Midi1));
    assert_eq!(port.protocol, Some(Protocol::Midi1));
    let input = rig.client.open_input(&port).expect("an input");
    let sysex8 = Ump::from_words(&[0x5008_0102, 0x0304_0506, 0x0708_090A, 0x0B0C_0D0E])
        .expect("a four-word packet");
    let note = Ump::masked([0x2090_3C64, 0, 0, 0]);
    device
        .client
        .send_to_subscribers(device.port, &sysex8)
        .expect("a send");
    device
        .client
        .send_to_subscribers(device.port, &note)
        .expect("a send");
    let received = arrivals(&rig, &input, 2);
    assert_eq!(received[0].ump, sysex8, "SysEx8 passes a MIDI 1.0 port");
    assert_eq!(received[1].ump, note);
    assert_eq!(input.losses().lost, 0);
    assert!(input.next_event().is_none());
}

/// An input whose queue is full counts what it cannot keep, and keeps what it has.
#[test]
fn a_full_queue_counts_what_it_loses() {
    let _slot = crate::support::slot();
    let rig = Rig::with("lose", |builder| builder.event_capacity(4));
    let device = Device::legacy("device", source());
    let input = rig
        .client
        .open_input(&rig.listed(&device.listed_as()))
        .expect("an input");
    let note = Voice::note_on(NoteNumber::new(60).unwrap(), U7::new(100).unwrap());
    for _ in 0..16 {
        device
            .client
            .send_channel_voice(device.port, MidiChannel::MIN, &note)
            .expect("a send");
    }
    // 4 are kept and 12 are lost, once all 16 have been delivered.
    rig.wait_until(|| input.losses().lost == 12);
    assert_eq!(arrivals(&rig, &input, 4).len(), 4);
    assert!(input.next_event().is_none());
    assert_eq!(
        input.losses().lost,
        12,
        "a loss is cumulative, not reset by reading"
    );
}

/// Closing an input returns when the system has let go of its client, so the port can be opened
/// again; the handle is not reused.
#[test]
fn closing_an_input_releases_its_client_and_the_port_opens_again() {
    let _slot = crate::support::slot();
    let rig = Rig::open("close");
    let device = Device::legacy("device", source());
    let looker = tutti_alsa::Client::open(&unique("looker"), tutti_alsa::MidiVersion::Midi2)
        .expect("a peer");
    let port = rig.listed(&device.listed_as());
    let before = clients_named(&looker, &rig.name);
    let input = rig.client.open_input(&port).expect("an input");
    assert_eq!(clients_named(&looker, &rig.name).len(), before.len() + 1);
    assert!(!input.is_closed());
    assert!(input.error().is_none());
    input.close().expect("a close that waited for the release");
    assert_eq!(
        clients_named(&looker, &rig.name),
        before,
        "no wait is left to do"
    );
    let again = rig.client.open_input(port.id).expect("an input again");
    assert!(!again.is_closed());
}

/// The kernel has queued what a port sent before it announces that the port is gone. It is tried
/// often, as the thread may also read the notes before the port goes.
#[test]
fn what_a_port_sent_before_it_vanished_arrives() {
    let _slot = crate::support::slot();
    let rig = Rig::open("last");
    for round in 0..50 {
        let device = Device::legacy("device", source());
        let port = rig.listed(&device.listed_as());
        let input = rig.client.open_input(&port).expect("an input");
        for key in 40..48 {
            let note = Voice::note_on(NoteNumber::new(key).unwrap(), U7::new(100).unwrap());
            device
                .client
                .send_channel_voice(device.port, MidiChannel::MIN, &note)
                .expect("a send");
        }
        drop(device);
        rig.wait_until(|| input.is_closed());
        let received = std::iter::from_fn(|| input.next_event()).count();
        assert_eq!(received, 8, "round {round}");
    }
}

/// A port that goes away ends the input that reads it, naming the port.
#[test]
fn an_input_whose_port_vanishes_ends() {
    let _slot = crate::support::slot();
    let rig = Rig::open("vanish");
    let device = Device::legacy("device", source());
    let port = rig.listed(&device.listed_as());
    let input = rig.client.open_input(&port).expect("an input");
    drop(device);
    rig.wait_until(|| input.is_closed());
    assert!(matches!(
        input.error(),
        Some(tutti_midi_os::Error::NotFound(handle)) if handle == port.id
    ));
}

/// A direction the port does not allow, and a handle that is not listed, are named.
#[test]
fn an_open_names_what_is_wrong() {
    let _slot = crate::support::slot();
    let rig = Rig::open("wrong");
    let reading = Device::legacy("reads", source());
    let writing = Device::legacy("writes", sink());
    let reads = rig.listed(&reading.listed_as());
    let writes = rig.listed(&writing.listed_as());
    assert!(matches!(
        rig.client.open_input(&writes),
        Err(tutti_midi_os::Error::WrongDirection { id: handle, .. }) if handle == writes.id
    ));
    assert!(matches!(
        rig.client.open_output(&reads),
        Err(tutti_midi_os::Error::WrongDirection { id: handle, .. }) if handle == reads.id
    ));
    // Nothing is listed under this number.
    assert!(matches!(
        rig.client.open_input(1_u64 << 33),
        Err(tutti_midi_os::Error::NotFound(_))
    ));
}
