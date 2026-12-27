//! What an output sends, and what it reports.

use std::sync::atomic::Ordering;
use std::sync::mpsc::TrySendError;
use std::time::Duration;

use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_ump::tutti_units::Losses;
use tutti_midi_os::{Builder, Error, PortDirection, PortId};

use crate::loopback::{FLEX_DATA, LoopOutput, Minimal, NOTE, NOTE_2, Rig, port, port_in};

fn rig_with_output() -> Rig {
    Rig::open(vec![
        port(1, PortDirection::Output),
        port(2, PortDirection::Input),
    ])
}

/// What an output sends is what the backend takes, in order, and loops back to an input on the
/// same port.
#[test]
fn what_is_sent_reaches_the_backend_in_order() {
    let rig = Rig::open(vec![port(1, PortDirection::Bidirectional)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    assert_eq!(output.port(), PortId::from(1));
    let second = tutti_midi_os::tutti_ump::Ump::masked([0x2090_3E64, 0, 0, 0]);
    output.send(&[NOTE, second]).unwrap();
    let sent: Vec<_> = rig
        .shared
        .sent
        .lock()
        .unwrap()
        .iter()
        .map(|(_, ump)| *ump)
        .collect();
    assert_eq!(sent, vec![NOTE, second]);
    assert_eq!(input.next_event().unwrap().ump, NOTE);
    assert_eq!(input.next_event().unwrap().ump, second);
}

/// What `send` answers a port in `protocol` for `packets`, and what the backend took.
fn sent(
    protocol: Option<Protocol>,
    byte_stream: bool,
    packets: &[Ump],
) -> (Result<(), Error>, usize) {
    let rig = Rig::open(vec![port_in(1, PortDirection::Output, protocol)]);
    rig.shared.byte_stream.store(byte_stream, Ordering::SeqCst);
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    let answer = output.send(packets);
    (answer, rig.shared.sent.lock().unwrap().len())
}

/// A packet the Protocol of the port does not use is refused by name before the backend, with its
/// position, and nothing of the call is sent (Type 0x4 on MIDI 1.0, M2-104 section 3.2).
#[test]
fn a_midi1_port_refuses_type_4_before_the_backend() {
    let (answer, taken) = sent(Some(Protocol::Midi1), false, &[NOTE, NOTE_2]);
    assert!(matches!(
        answer,
        Err(Error::NotInProtocol {
            index: 1,
            protocol: Protocol::Midi1
        })
    ));
    assert_eq!(taken, 0);
}

#[test]
fn an_output_says_what_it_takes_of_its_protocol() {
    let rig = Rig::open(vec![port_in(
        1,
        PortDirection::Output,
        Some(Protocol::Midi1),
    )]);
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    assert!(output.takes(NOTE));
    assert!(output.takes(FLEX_DATA));
    // A MIDI 2.0 note.
    assert!(!output.takes(NOTE_2));
}

/// Flex Data is a type the MIDI 1.0 Protocol uses (section 3.2.1.2): it is sent.
#[test]
fn a_midi1_port_takes_flex_data() {
    let (answer, taken) = sent(Some(Protocol::Midi1), false, &[FLEX_DATA, NOTE]);
    assert!(answer.is_ok());
    assert_eq!(taken, 2);
}

/// A MIDI 2.0 port refuses Type 0x2 (section 3.3.1) and takes Type 0x4 and Flex Data.
#[test]
fn a_midi2_port_refuses_type_2() {
    let (answer, taken) = sent(Some(Protocol::Midi2), false, &[NOTE_2, NOTE]);
    assert!(matches!(
        answer,
        Err(Error::NotInProtocol {
            index: 1,
            protocol: Protocol::Midi2
        })
    ));
    assert_eq!(taken, 0);
    let (answer, taken) = sent(Some(Protocol::Midi2), false, &[NOTE_2, FLEX_DATA]);
    assert!(answer.is_ok());
    assert_eq!(taken, 2);
}

/// A port whose Protocol is not agreed refuses nothing.
#[test]
fn a_port_with_no_protocol_refuses_nothing() {
    let (answer, taken) = sent(None, false, &[NOTE, NOTE_2, FLEX_DATA]);
    assert!(answer.is_ok());
    assert_eq!(taken, 3);
}

/// A byte stream refuses what has no bytes on it (section 6.2), by its own name; the Protocol is
/// asked first.
#[test]
fn a_byte_stream_port_refuses_what_has_no_bytes() {
    let (answer, taken) = sent(Some(Protocol::Midi1), true, &[NOTE, FLEX_DATA]);
    assert!(matches!(answer, Err(Error::NoByteStreamForm { index: 1 })));
    assert_eq!(taken, 0);
    let (answer, _) = sent(Some(Protocol::Midi1), true, &[FLEX_DATA, NOTE_2]);
    assert!(matches!(answer, Err(Error::NoByteStreamForm { index: 0 })));
    let (answer, _) = sent(Some(Protocol::Midi1), true, &[NOTE_2, FLEX_DATA]);
    assert!(matches!(answer, Err(Error::NotInProtocol { index: 0, .. })));
    let (answer, taken) = sent(Some(Protocol::Midi1), true, &[NOTE]);
    assert!(answer.is_ok());
    assert_eq!(taken, 1);
}

/// An empty send reaches no backend.
#[test]
fn an_empty_send_is_taken_by_nobody() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    output.send(&[]).unwrap();
    assert!(rig.shared.sent.lock().unwrap().is_empty());
}

/// `send_at` counts the packets the port does not take refused, holds the rest, and the call is
/// accepted.
#[test]
fn send_at_counts_the_refused_and_holds_the_rest() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    let at = rig.client.now() + Duration::from_secs(60);
    output.send_at(at, &[NOTE_2, NOTE, NOTE_2]).unwrap();
    assert_eq!(output.unsent(), Losses::refused(2));
    assert_eq!(output.scheduled(), 1);
}

/// `send_at` on a MIDI 1.0 byte stream counts Flex Data refused too (section 6.2), and on a MIDI
/// 2.0 port a Type 0x2 packet.
#[test]
fn send_at_counts_what_the_wire_and_the_protocol_refuse() {
    let rig = Rig::open(vec![port_in(
        1,
        PortDirection::Output,
        Some(Protocol::Midi1),
    )]);
    rig.shared.byte_stream.store(true, Ordering::SeqCst);
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    let at = rig.client.now() + Duration::from_secs(60);
    output.send_at(at, &[FLEX_DATA, NOTE, NOTE_2]).unwrap();
    assert_eq!(output.unsent(), Losses::refused(2));
    assert_eq!(output.scheduled(), 1);

    let rig = Rig::open(vec![port_in(
        1,
        PortDirection::Output,
        Some(Protocol::Midi2),
    )]);
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    output.send_at(at, &[NOTE, FLEX_DATA, NOTE_2]).unwrap();
    assert_eq!(output.unsent(), Losses::refused(1));
    assert_eq!(output.scheduled(), 2);
}

/// A `send_at` the backend cannot hold is refused whole with the packets, and nothing is scheduled.
#[test]
fn a_send_at_that_does_not_fit_comes_back_whole() {
    let rig = rig_with_output();
    rig.shared.schedule_capacity.store(1, Ordering::SeqCst);
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    let at = rig.client.now() + Duration::from_secs(60);
    match output.send_at(at, &[NOTE, NOTE]) {
        Err(TrySendError::Full(packets)) => assert_eq!(packets, vec![NOTE, NOTE]),
        other => panic!("expected the packets back, got {other:?}"),
    }
    assert_eq!(output.scheduled(), 0);
}

/// A destination that takes a prefix is `WouldBlock` with the packets taken, as the backend says.
#[test]
fn would_block_carries_what_was_taken() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    *rig.shared.send_error.lock().unwrap() = Some(Error::WouldBlock { taken: 1 });
    assert!(matches!(
        output.send(&[NOTE, NOTE]),
        Err(Error::WouldBlock { taken: 1 })
    ));
    assert!(!output.is_closed());
}

/// A port the system closed is `Closed`, and the output reads closed from then on.
#[test]
fn a_port_the_system_closed_closes_the_output() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    *rig.shared.send_error.lock().unwrap() = Some(Error::Closed);
    assert!(matches!(output.send(&[NOTE]), Err(Error::Closed)));
    assert!(output.is_closed());
    assert!(
        matches!(output.error(), Some(Error::Closed)),
        "the end is named"
    );
    assert!(matches!(output.send(&[NOTE]), Err(Error::Closed)));
}

/// A `send_at` the backend answers `Disconnected` closes the output, named `Closed`.
#[test]
fn a_disconnected_send_at_closes_the_output() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    rig.shared
        .send_at_disconnected
        .store(true, Ordering::SeqCst);
    assert!(matches!(
        output.send_at(rig.client.now(), &[NOTE]),
        Err(TrySendError::Disconnected(_))
    ));
    assert!(output.is_closed());
    assert!(matches!(output.error(), Some(Error::Closed)));
}

/// A `WouldBlock` that claims all the packets, or more than there are, is the backend's mistake,
/// named; the prefix it may claim is fewer than the call has.
#[test]
fn a_would_block_that_counts_wrongly_is_the_backends_mistake() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    for taken in [2, 3, 99] {
        *rig.shared.send_error.lock().unwrap() = Some(Error::WouldBlock { taken });
        match output.send(&[NOTE, NOTE]) {
            Err(Error::Os {
                call: "backend", ..
            }) => {}
            other => panic!("{taken} of 2 taken: expected the backend's mistake, got {other:?}"),
        }
    }
    *rig.shared.send_error.lock().unwrap() = Some(Error::WouldBlock { taken: 0 });
    assert!(matches!(
        output.send(&[NOTE, NOTE]),
        Err(Error::WouldBlock { taken: 0 })
    ));
}

/// An error only the crate gives, returned by a backend, is named as the backend's mistake.
#[test]
fn an_error_only_the_crate_gives_is_the_backends_mistake() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    for error in [
        Error::NotReady,
        Error::NotInProtocol {
            index: 0,
            protocol: Protocol::Midi1,
        },
        Error::NoByteStreamForm { index: 0 },
        Error::WrongDirection {
            id: PortId::from(1),
            needed: PortDirection::Input,
        },
    ] {
        *rig.shared.send_error.lock().unwrap() = Some(error);
        assert!(matches!(
            output.send(&[NOTE]),
            Err(Error::Os {
                call: "backend",
                ..
            })
        ));
    }
    *rig.shared.open_error.lock().unwrap() = Some(Error::NotReady);
    assert!(matches!(
        rig.client.open_output(PortId::from(1)),
        Err(Error::Os {
            call: "backend",
            ..
        })
    ));
}

/// An output the backend fails reads closed, calls the hook once and keeps the first error.
#[test]
fn a_failed_output_reads_closed_calls_the_hook_once_and_keeps_the_first_error() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    let sink = output.as_custom::<LoopOutput>().unwrap().sink().clone();
    let before = rig.hook_calls();
    sink.fail(Error::ResourceBusy);
    sink.fail(Error::PermissionDenied);
    assert_eq!(rig.hook_calls(), before + 1);
    assert!(output.is_closed() && sink.is_closed());
    assert!(matches!(output.error(), Some(Error::ResourceBusy)));
    assert!(matches!(output.send(&[NOTE]), Err(Error::Closed)));
    assert!(matches!(
        output.send_at(rig.client.now(), &[NOTE]),
        Err(TrySendError::Disconnected(_))
    ));
}

/// The losses a backend reports are the output's `unsent`, and a close that gives up reports what
/// it gave up on in its error.
#[test]
fn close_reports_what_it_gave_up_on() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    let at = rig.client.now() + Duration::from_secs(60);
    output.send_at(at, &[NOTE, NOTE, NOTE]).unwrap();
    assert_eq!(output.scheduled(), 3);
    let sink = output.as_custom::<LoopOutput>().unwrap().sink().clone();
    sink.lose(Losses::lost(1));
    assert_eq!(output.unsent(), Losses::lost(1));
    match output.close() {
        Err(Error::TimedOut { unsent, .. }) => assert_eq!(unsent, Losses::lost(3)),
        other => panic!("expected a timed out close, got {other:?}"),
    }
    assert_eq!(rig.shared.handle_closes.load(Ordering::SeqCst), 1);
}

/// A closed output refuses what follows.
#[test]
fn a_closed_client_closes_its_outputs() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    rig.client.close();
    assert!(output.is_closed());
    assert!(matches!(output.send(&[NOTE]), Err(Error::Closed)));
    assert!(rig.shared.sent.lock().unwrap().is_empty());
}

/// A backend with only what the traits require holds nothing for later and refuses a timed send by
/// name: the defaults are `Full`, no packets scheduled, and no capability.
#[test]
fn the_defaults_of_the_traits_are_refusals_and_nothing() {
    let client = Builder::new()
        .custom(|context| {
            context.list(tutti_midi_os::custom::Listing::new(vec![port(
                1,
                PortDirection::Output,
            )]));
            Ok(Minimal)
        })
        .open()
        .unwrap();
    let output = client.open_output(PortId::from(1)).unwrap();
    match output.send_at(client.now(), &[NOTE]) {
        Err(TrySendError::Full(packets)) => assert_eq!(packets, vec![NOTE]),
        other => panic!("expected Full, got {other:?}"),
    }
    assert_eq!(output.scheduled(), 0);
    assert_eq!(
        client.capabilities(),
        tutti_midi_os::Capabilities::default()
    );
    output.close().unwrap();
}
