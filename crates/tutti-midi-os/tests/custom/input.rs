//! What an input receives, and what ends one.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_ump::tutti_units::Losses;
use tutti_midi_os::{Error, PortDirection, PortId};

use crate::loopback::{FLEX_DATA, NOTE, NOTE_2, Rig, port, port_in};

fn key(number: u32) -> Ump {
    Ump::masked([0x2090_0064 | (number << 8), 0, 0, 0])
}

/// What the backend pushes is read oldest first, with the instants it gave, and the hook is
/// called once for the batch the backend notifies.
#[test]
fn arrivals_are_read_in_order() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let before = rig.hook_calls();
    let sink = rig.loopback().sink_of(PortId::from(1));
    let at = sink.now();
    for number in 0..3 {
        sink.push(tutti_midi_os::Arrival::new(key(number), at));
    }
    sink.notify();
    assert_eq!(rig.hook_calls(), before + 1);
    let read: Vec<_> = std::iter::from_fn(|| input.next_event()).collect();
    assert_eq!(
        read.iter().map(|arrival| arrival.ump).collect::<Vec<_>>(),
        vec![key(0), key(1), key(2)]
    );
    assert!(read.iter().all(|arrival| arrival.arrived_at == at));
    assert!(input.next_event().is_none());
}

/// The input reports the port and protocol it was opened on.
#[test]
fn an_input_names_its_port_and_protocol() {
    let rig = Rig::open(vec![port(4, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(4)).unwrap();
    assert_eq!(input.port(), PortId::from(4));
    assert_eq!(input.protocol(), port(4, PortDirection::Input).protocol);
}

/// Arrivals past the capacity are counted lost, and the oldest are kept.
#[test]
fn arrivals_past_the_capacity_are_counted_lost() {
    let rig = Rig::with(vec![port(1, PortDirection::Input)], |builder| {
        builder.event_capacity(2)
    });
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    for number in 0..5 {
        rig.loopback().deliver(PortId::from(1), key(number));
    }
    assert_eq!(input.losses().lost, 3);
    assert_eq!(input.next_event().unwrap().ump, key(0));
    assert_eq!(input.next_event().unwrap().ump, key(1));
    assert!(input.next_event().is_none());
}

/// A loss the backend counts is the input's loss, and adds to the ones of a full queue.
#[test]
fn a_loss_the_backend_counts_is_counted() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let sink = rig.loopback().sink_of(PortId::from(1));
    sink.lose(Losses::lost(2));
    sink.lose(Losses::lost(1));
    assert_eq!(input.losses().lost, 3);
    // Reading does not reset it.
    assert_eq!(input.losses().lost, 3);
}

/// An input that ended on an error takes nothing more, and keeps what it had: what is pushed after
/// the end is not queued and not counted, and the hook is not called for it.
#[test]
fn an_ended_input_takes_nothing_more_and_keeps_what_it_has() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let sink = rig.loopback().sink_of(PortId::from(1));
    rig.loopback().deliver(PortId::from(1), key(1));
    sink.fail(Error::ResourceBusy);
    let calls = rig.hook_calls();
    sink.push(tutti_midi_os::Arrival::new(key(2), sink.now()));
    sink.lose(Losses::lost(5));
    sink.notify();
    assert_eq!(rig.hook_calls(), calls, "no hook for an input that ended");
    assert_eq!(input.next_event().unwrap().ump, key(1));
    assert!(
        input.next_event().is_none(),
        "nothing pushed after the end is queued"
    );
    assert_eq!(
        input.losses().lost,
        0,
        "nothing lost after the end is counted"
    );
}

/// An input the application closed takes nothing more: nothing is delivered or counted, the hook is
/// not called for it, and the backend was told once.
#[test]
fn a_closed_input_takes_nothing_more() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let sink = rig.loopback().sink_of(PortId::from(1));
    rig.loopback().deliver(PortId::from(1), key(1));
    assert!(!sink.is_closed());
    let reads = rig.hook_calls();
    input.close().unwrap();
    assert!(sink.is_closed());
    sink.push(tutti_midi_os::Arrival::new(key(2), sink.now()));
    sink.lose(Losses::lost(5));
    sink.notify();
    assert_eq!(
        rig.hook_calls(),
        reads,
        "no hook for an input that is closed"
    );
    assert_eq!(rig.shared.handle_closes.load(Ordering::SeqCst), 1);
}

/// What arrived before the input was closed is still read from a handle kept by the client's
/// other half: dropping the input discards it, and closing the client first leaves it readable.
#[test]
fn a_closed_client_delivers_nothing_but_keeps_what_arrived() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let sink = rig.loopback().sink_of(PortId::from(1));
    rig.loopback().deliver(PortId::from(1), key(1));
    rig.client.close();
    assert!(input.is_closed() && sink.is_closed());
    sink.push(tutti_midi_os::Arrival::new(key(2), sink.now()));
    sink.lose(Losses::lost(3));
    assert_eq!(input.next_event().unwrap().ump, key(1));
    assert!(input.next_event().is_none());
    assert_eq!(input.losses().lost, 0);
}

/// A port that is gone ends the input open on it with `NotFound`, and the hook is called by the
/// listing.
#[test]
fn a_port_that_goes_ends_its_input_with_not_found() {
    let rig = Rig::open(vec![
        port(1, PortDirection::Input),
        port(2, PortDirection::Input),
    ]);
    let ended = rig.client.open_input(PortId::from(1)).unwrap();
    let kept = rig.client.open_input(PortId::from(2)).unwrap();
    rig.loopback().list(vec![port(2, PortDirection::Input)]);
    assert!(ended.is_closed());
    assert!(matches!(ended.error(), Some(Error::NotFound(handle)) if handle == PortId::from(1)));
    assert!(!kept.is_closed() && kept.error().is_none());
}

/// A port that goes while the backend is still opening it ends the input, with no report of the
/// port left to end it: the crate noted the handle before the backend was asked.
#[test]
fn a_port_that_goes_while_the_backend_opens_ends_the_input() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    *rig.shared.while_opening.lock().unwrap() = Some(Box::new(|context| {
        context.list(tutti_midi_os::custom::Listing::new(Vec::new()));
    }));
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    assert!(input.is_closed());
    assert!(matches!(input.error(), Some(Error::NotFound(_))));
}

/// A failure the backend reports ends the input, calls the hook once, and the first error stays.
#[test]
fn a_failed_input_reads_closed_calls_the_hook_once_and_keeps_the_first_error() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let sink = rig.loopback().sink_of(PortId::from(1));
    let before = rig.hook_calls();
    sink.fail(Error::ResourceBusy);
    sink.fail(Error::PermissionDenied);
    assert_eq!(rig.hook_calls(), before + 1);
    assert!(input.is_closed());
    assert!(matches!(input.error(), Some(Error::ResourceBusy)));
    assert!(
        !rig.client.is_closed(),
        "one input's failure is not the client's"
    );
}

/// A call is checked before the backend is asked: before `Ready`, a stale handle, the wrong
/// direction and a closed client never reach it.
#[test]
fn opening_is_checked_before_the_backend_is_asked() {
    let rig = Rig::open(vec![port(1, PortDirection::Output)]);
    assert!(matches!(
        rig.client.open_input(PortId::from(1)),
        Err(Error::WrongDirection { .. })
    ));
    assert!(matches!(
        rig.client.open_input(PortId::from(9)),
        Err(Error::NotFound(_))
    ));
    rig.client.close();
    assert!(matches!(
        rig.client.open_input(PortId::from(1)),
        Err(Error::Closed)
    ));
    assert_eq!(rig.shared.opens.load(Ordering::SeqCst), 0);
}

/// Before the first listing is complete nothing opens.
#[test]
fn nothing_opens_before_the_first_listing() {
    use tutti_midi_os::Builder;
    use tutti_midi_os::custom::Context;

    // A backend that lists nothing at all, so `Ready` never comes.
    let client = Builder::new()
        .custom(|_: Context| Ok(crate::loopback::Minimal))
        .open()
        .unwrap();
    assert!(matches!(
        client.open_input(PortId::from(1)),
        Err(Error::NotReady)
    ));
    assert!(matches!(
        client.open_output(PortId::from(1)),
        Err(Error::NotReady)
    ));
}

/// An error of the backend's `open_input` is the caller's, and nothing stays open.
#[test]
fn an_open_error_is_the_callers() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    *rig.shared.open_error.lock().unwrap() = Some(Error::ResourceBusy);
    assert!(matches!(
        rig.client.open_input(PortId::from(1)),
        Err(Error::ResourceBusy)
    ));
    // The next open is not refused.
    assert!(rig.client.open_input(PortId::from(1)).is_ok());
}

/// A hook that panics while an input notifies ends that input with `Panicked`, not the client.
#[test]
fn a_hook_that_panics_ends_the_input_that_notified() {
    let panicking = Arc::new(AtomicBool::new(false));
    let rig = Rig::with(vec![port(1, PortDirection::Input)], |builder| {
        let panicking = Arc::clone(&panicking);
        builder.notify(move || {
            assert!(!panicking.load(Ordering::SeqCst), "the hook panics");
        })
    });
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    panicking.store(true, Ordering::SeqCst);
    let sink = rig.loopback().sink_of(PortId::from(1));
    sink.push(tutti_midi_os::Arrival::new(key(1), sink.now()));
    sink.notify();
    assert!(matches!(input.error(), Some(Error::Panicked)));
    assert!(!rig.client.is_closed());
    assert_eq!(
        input.next_event().unwrap().ump,
        key(1),
        "the arrival was queued first"
    );
}

/// The instants of an input are kept to `[the one before, now]`: one ahead of the clock is brought
/// back to it, and one before the previous is brought up to it.
#[test]
fn arrival_instants_are_kept_between_the_previous_and_now() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let sink = rig.loopback().sink_of(PortId::from(1));
    let far = sink.now() + std::time::Duration::from_secs(3600);
    sink.push(tutti_midi_os::Arrival::new(key(1), far));
    let after = sink.now();
    let first = input.next_event().unwrap();
    assert!(
        first.arrived_at <= after,
        "an instant ahead of the clock is brought back to it"
    );
    assert!(first.arrived_at < far);
    // An instant before the previous one does not run backward.
    sink.push(tutti_midi_os::Arrival::new(
        key(2),
        tutti_midi_os::tutti_ump::Instant::from_micros(0),
    ));
    let second = input.next_event().unwrap();
    assert_eq!(second.arrived_at, first.arrived_at);
}

/// What an input reads after `pushed` is pushed on it, and what it counts lost: the packets of the
/// types its port's Protocol uses arrive, the rest are counted (M2-104 sections 3.2, 3.3.1).
fn pushed(
    protocol: Option<Protocol>,
    byte_stream: bool,
    pushed: &[tutti_midi_os::tutti_ump::Ump],
) -> (Vec<tutti_midi_os::tutti_ump::Ump>, u64) {
    let rig = Rig::open(vec![port_in(1, PortDirection::Input, protocol)]);
    rig.shared.byte_stream.store(byte_stream, Ordering::SeqCst);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let sink = rig.loopback().sink_of(PortId::from(1));
    for ump in pushed {
        sink.push(tutti_midi_os::Arrival::new(*ump, sink.now()));
    }
    let read = std::iter::from_fn(|| input.next_event())
        .map(|arrival| arrival.ump)
        .collect();
    (read, input.losses().lost)
}

/// A MIDI 1.0 input counts Type 0x4 lost and takes the other types, Flex Data among them (M2-104
/// sections 3.2 and 3.2.1.2).
#[test]
fn a_midi1_input_loses_type_4_only() {
    let (read, lost) = pushed(Some(Protocol::Midi1), false, &[NOTE_2, NOTE, FLEX_DATA]);
    assert_eq!(read, [NOTE, FLEX_DATA]);
    assert_eq!(lost, 1);
}

/// A MIDI 2.0 input counts Type 0x2 lost and takes the other types (section 3.3.1).
#[test]
fn a_midi2_input_loses_type_2_only() {
    let (read, lost) = pushed(Some(Protocol::Midi2), false, &[NOTE, NOTE_2, FLEX_DATA]);
    assert_eq!(read, [NOTE_2, FLEX_DATA]);
    assert_eq!(lost, 1);
}

/// An input whose Protocol is not agreed takes everything.
#[test]
fn an_input_with_no_protocol_takes_everything() {
    let (read, lost) = pushed(None, false, &[NOTE, NOTE_2, FLEX_DATA]);
    assert_eq!(read, [NOTE, NOTE_2, FLEX_DATA]);
    assert_eq!(lost, 0);
}

/// An input of a MIDI 1.0 byte stream also counts lost what has no bytes there (section 6.2).
#[test]
fn a_byte_stream_input_loses_what_has_no_bytes() {
    let (read, lost) = pushed(Some(Protocol::Midi1), true, &[FLEX_DATA, NOTE, NOTE_2]);
    assert_eq!(read, [NOTE]);
    assert_eq!(lost, 2);
}

/// An open that a close overtakes is refused as closed, and the handle the backend made is let
/// go.
#[test]
fn an_open_that_a_close_overtakes_is_refused_and_released() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let (opening, hold_open) = std::sync::mpsc::channel::<()>();
    let (closed, wait_closed) = std::sync::mpsc::channel::<()>();
    let wait_closed = std::sync::Mutex::new(wait_closed);
    *rig.shared.while_opening.lock().unwrap() = Some(Box::new(move |_| {
        let _ = opening.send(());
        let _ = wait_closed.lock().unwrap().recv();
    }));
    let opened = std::thread::scope(|scope| {
        let opener = scope.spawn(|| rig.client.open_input(PortId::from(1)));
        hold_open.recv().unwrap();
        rig.client.close();
        closed.send(()).unwrap();
        opener.join().unwrap()
    });
    assert!(matches!(opened, Err(Error::Closed)));
    assert_eq!(rig.shared.releases.load(Ordering::SeqCst), 1);
}

/// An `Input::close` that the backend cannot finish is the backend's error, as it gave it.
#[test]
fn an_input_close_that_times_out_says_so() {
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    *rig.shared.input_close_error.lock().unwrap() =
        Some(Error::timed_out("the system to let go of the port"));
    assert!(matches!(input.close(), Err(Error::TimedOut { .. })));
}

/// A port whose protocol is not agreed (`None`) takes every packet: the specification gives no
/// default, so nothing is dropped on a guess, and `send` refuses nothing either.
#[test]
fn a_port_with_no_agreed_protocol_takes_any_packet() {
    let mut unagreed = port(1, PortDirection::Bidirectional);
    unagreed.protocols = Some(tutti_midi_os::tutti_ump::discovery::Protocols::Both);
    unagreed.protocol = None;
    let rig = Rig::open(vec![unagreed]);
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    let output = rig.client.open_output(PortId::from(1)).unwrap();
    assert_eq!(input.protocol(), None);
    assert_eq!(output.protocol(), None);
    let sink = rig.loopback().sink_of(PortId::from(1));
    sink.push(tutti_midi_os::Arrival::new(
        crate::loopback::NOTE_2,
        sink.now(),
    ));
    assert_eq!(input.next_event().unwrap().ump, crate::loopback::NOTE_2);
    assert_eq!(input.losses().lost, 0);
    output.send(&[crate::loopback::NOTE_2]).unwrap();
    assert_eq!(rig.shared.sent.lock().unwrap().len(), 1);
}
