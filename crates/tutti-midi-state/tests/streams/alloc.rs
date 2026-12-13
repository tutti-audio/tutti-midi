//! Cutting a batch into messages allocates nothing (the crate's documented guarantee): the span
//! reading runs inside `rt_alloc::in_block`, which aborts the test on an allocation or a free.

use crate::rt_alloc::in_block;
use tutti_midi_state::{Continuation, spans};
use tutti_ump::sysex7::Form;
use tutti_ump::sysex7::Packet;
use tutti_ump::{Message, MidiGroup, Ump};

fn sysex7(status: Form) -> Ump {
    Ump::from(Message::SysEx7(
        MidiGroup::MIN,
        Packet::new(status, &[1, 2]).unwrap(),
    ))
}

/// A framed message of several packets, a packet marked as continuing it and a lone packet are
/// cut as two messages (M2-104 section 7.7.1 framing, then the marked continuation), walked
/// to the end and again from a clone of the iterator.
/// Spec: m2-104/7.7.1#1
#[test]
fn cutting_a_batch_into_spans_allocates_nothing() {
    let note = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let batch = [
        (sysex7(Form::Start), Continuation::Starts),
        (sysex7(Form::End), Continuation::Starts),
        (note, Continuation::Continues),
        (note, Continuation::Starts),
    ];
    let (mut lens, mut again) = ([0; 2], 0);
    in_block(|| {
        let cuts = spans(&batch, |p| p.0, |p| p.1);
        again = cuts.clone().count();
        for (slot, message) in lens.iter_mut().zip(cuts) {
            *slot = message.len();
        }
    });
    assert_eq!(lens, [3, 1]);
    assert_eq!(again, 2);
}
