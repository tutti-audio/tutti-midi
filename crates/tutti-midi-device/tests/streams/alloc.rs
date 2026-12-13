//! Cutting a batch into messages allocates nothing (the crate's documented guarantee): the span
//! reading runs inside `rt_alloc::in_block`, which aborts the test on an allocation or a free.

use crate::rt_alloc::in_block;
use tutti_ump::assembler::messages;
use tutti_ump::sysex7::Form;
use tutti_ump::sysex7::Packet;
use tutti_ump::{Message, MidiGroup, Ump};

fn sysex7(status: Form) -> Ump {
    Ump::from(Message::SysEx7(
        MidiGroup::MIN,
        Packet::new(status, &[1, 2]).unwrap(),
    ))
}

/// A framed message of several packets and two lone packets are cut as three messages
/// (M2-104 section 7.7.1 framing), walked
/// to the end and again from a clone of the iterator.
/// Spec: m2-104/7.7.1#1
#[test]
fn cutting_a_batch_into_messages_allocates_nothing() {
    let note = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let batch = [sysex7(Form::Start), sysex7(Form::End), note, note];
    let (mut lens, mut again) = ([0; 3], 0);
    in_block(|| {
        let cuts = messages(&batch, |p| *p);
        again = cuts.clone().count();
        for (slot, message) in lens.iter_mut().zip(cuts) {
            *slot = message.len();
        }
    });
    assert_eq!(lens, [2, 1, 1]);
    assert_eq!(again, 3);
}
