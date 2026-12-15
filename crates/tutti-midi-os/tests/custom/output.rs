//! What an output sends, and what it reports.

use std::sync::atomic::Ordering;
use std::sync::mpsc::TrySendError;
use std::time::Duration;

use tutti_midi_os::tutti_ump::tutti_units::Losses;
use tutti_midi_os::{Builder, Error, PortDirection, PortId};

use crate::loopback::{LoopOutput, Minimal, NOTE, NOTE_2, Rig, port};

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

/// A packet with no MIDI 1.0 form on a MIDI 1.0 port is refused by name before the backend, with
/// its position, and nothing of the call is sent.
#[test]
fn a_packet_with_no_midi1_form_is_refused_before_the_backend() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    assert!(matches!(
        output.send(&[NOTE, NOTE_2]),
        Err(Error::NoMidi1Form { index: 1 })
    ));
    assert!(rig.shared.sent.lock().unwrap().is_empty());
}

/// An empty send reaches no backend.
#[test]
fn an_empty_send_is_taken_by_nobody() {
    let rig = rig_with_output();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    output.send(&[]).unwrap();
    assert!(rig.shared.sent.lock().unwrap().is_empty());
}

/// `send_at` counts the packets with no MIDI 1.0 form refused, holds the rest, and the call is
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
        Error::NoMidi1Form { index: 0 },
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
    sink.fail(Error::Denied);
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
