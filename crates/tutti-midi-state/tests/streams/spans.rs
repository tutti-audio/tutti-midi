//! `spans`: the wire's framing (tested in `tutti-ump`'s `message_spans`) and the packets a sender
//! marks as continuing the one before.

use tutti_midi_state::{Continuation, spans};
use tutti_ump::sysex::Sysex7Packet;
use tutti_ump::{Form, Message, MidiGroup, Ump};

const G: MidiGroup = MidiGroup::MIN;

fn sysex7(status: Form) -> Ump {
    Ump::from(Message::Sysex7(
        G,
        Sysex7Packet::new(status, &[1, 2]).unwrap(),
    ))
}

fn note() -> Ump {
    Ump([0x4090_3C00, 0x8000_0000, 0, 0])
}

#[test]
fn packets_joined_to_the_one_before_are_its_message() {
    let batch = [
        (note(), Continuation::Starts),
        (note(), Continuation::Continues),
        (note(), Continuation::Continues),
        (note(), Continuation::Starts),
    ];
    let lens: Vec<_> = spans(&batch, |p| p.0, |p| p.1)
        .map(<[(Ump, Continuation)]>::len)
        .collect();
    assert_eq!(lens, [3, 1]);
}

/// A packet marked as continuing one is held with it inside a framed message too: the cut never
/// falls between the packets of a sysex run and the continuation after its end.
/// Spec: m2-104/7.7.1#1
#[test]
fn a_continuation_after_a_framed_message_extends_it() {
    use Form::{End, Start};
    let batch = [
        (sysex7(Start), Continuation::Starts),
        (sysex7(End), Continuation::Starts),
        (note(), Continuation::Continues),
        (note(), Continuation::Starts),
    ];
    let lens: Vec<_> = spans(&batch, |p| p.0, |p| p.1)
        .map(<[(Ump, Continuation)]>::len)
        .collect();
    assert_eq!(lens, [3, 1]);
}
