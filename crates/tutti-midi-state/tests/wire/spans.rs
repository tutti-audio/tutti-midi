//! `spans`, which cuts a batch of packets into the messages that must stay together.

use core::num::NonZeroU16;

use tutti_midi_state::{Continuation, spans};
use tutti_ump::flex::{Flex, FlexAddress, FlexTextKind};
use tutti_ump::mds::{MixedDataChunkSize, MixedDataHeader, MixedDataIdentity};
use tutti_ump::stream::Stream;
use tutti_ump::sysex::Sysex7Packet;
use tutti_ump::{Data128, Form, ManufacturerId, Message, MidiGroup, U4, Ump};

const G: MidiGroup = MidiGroup::MIN;

fn sysex7(status: Form) -> Ump {
    Ump::from(Message::Sysex7(
        G,
        Sysex7Packet::new(status, &[1, 2]).unwrap(),
    ))
}

/// A SysEx 8 packet of one data byte (message type 5, `# of bytes` 2: the Stream ID and the byte).
fn sysex8(status: Form, stream: u8) -> Ump {
    let status = u32::from(status as u8);
    Ump([
        0x5000_0000 | status << 20 | 2 << 16 | u32::from(stream) << 8 | 1,
        0,
        0,
        0,
    ])
}

fn name(at: Form) -> Ump {
    Ump::from(Message::Stream(Stream::EndpointName(at, [b'a'; 14])))
}

fn note() -> Ump {
    Ump([0x4090_3C00, 0x8000_0000, 0, 0])
}

fn lens(batch: &[Ump]) -> Vec<usize> {
    spans(batch, |ump| *ump, |_| Continuation::Starts)
        .map(<[Ump]>::len)
        .collect()
}

#[test]
fn a_sysex7_run_from_start_to_end_is_one_message() {
    use Form::{Continue, End, Start};
    let batch = [
        sysex7(Start),
        sysex7(Continue),
        sysex7(Continue),
        sysex7(End),
        note(),
    ];
    assert_eq!(lens(&batch), [4, 1]);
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

#[test]
fn a_complete_packet_is_a_message_of_one() {
    let batch = [sysex7(Form::Complete), note(), note()];
    assert_eq!(lens(&batch), [1, 1, 1]);
}

#[test]
fn a_run_the_batch_ends_inside_ends_with_the_batch() {
    use Form::{Continue, Start};
    assert_eq!(lens(&[note(), sysex7(Start), sysex7(Continue)]), [1, 2]);
}

#[test]
fn a_run_another_message_interrupts_ends_before_it() {
    use Form::{Continue, Start};
    let batch = [sysex7(Start), sysex7(Continue), note(), sysex7(Continue)];
    assert_eq!(lens(&batch), [2, 1, 1]);
}

#[test]
fn a_continuation_or_end_with_no_start_is_a_message_of_one() {
    use Form::{Continue, End};
    assert_eq!(lens(&[sysex7(Continue), sysex7(End)]), [1, 1]);
}

#[test]
fn interleaved_sysex8_streams_are_one_message_until_both_close() {
    use Form::{End, Start};
    let batch = [
        sysex8(Start, 1),
        sysex8(Start, 2),
        sysex8(End, 2),
        sysex8(End, 1),
        note(),
    ];
    assert_eq!(lens(&batch), [4, 1]);
    let one_left_open = [sysex8(Start, 1), sysex8(Start, 2), sysex8(End, 2)];
    assert_eq!(lens(&one_left_open), [3], "the batch ends inside stream 1");
}

#[test]
fn the_spans_iterator_clones_at_its_place() {
    use Form::{End, Start};
    let batch = [sysex7(Start), sysex7(End), note()];
    let mut spans = spans(&batch, |ump| *ump, |_| Continuation::Starts);
    assert_eq!(spans.next().map(<[Ump]>::len), Some(2));
    let rest = spans.clone();
    assert_eq!(spans.map(<[Ump]>::len).collect::<Vec<_>>(), [1]);
    assert_eq!(rest.map(<[Ump]>::len).collect::<Vec<_>>(), [1]);
}

#[test]
fn a_real_time_message_inside_a_sysex7_run_belongs_to_it() {
    use Form::{End, Start};
    let clock = Ump::from(Message::System(
        MidiGroup::MIN,
        tutti_ump::System::TimingClock,
    ));
    let batch = [sysex7(Start), clock, sysex7(End), clock];
    assert_eq!(lens(&batch), [3, 1]);
}

#[test]
fn a_packet_of_another_group_inside_a_run_belongs_to_it() {
    use Form::{End, Start};
    let elsewhere = Ump([0x4191_3C00, 0x8000_0000, 0, 0]);
    let batch = [sysex7(Start), elsewhere, sysex7(End)];
    assert_eq!(lens(&batch), [3]);
    let same_group = note();
    assert_eq!(lens(&[sysex7(Start), same_group, sysex7(End)]), [1, 1, 1]);
}

#[test]
fn midi_time_code_on_the_runs_group_ends_it_but_real_time_does_not() {
    use Form::{End, Start};
    let mtc = Ump::from(Message::System(
        MidiGroup::MIN,
        tutti_ump::System::TimeCode(tutti_ump::U7::new(0x21).unwrap()),
    ));
    assert_eq!(lens(&[sysex7(Start), mtc, sysex7(End)]), [1, 1, 1]);
}

#[test]
fn a_ump_stream_message_inside_a_run_belongs_to_it() {
    use Form::{End, Start};
    let stream = Ump::from(Message::Stream(Stream::StartOfClip));
    assert_eq!(lens(&[sysex7(Start), stream, sysex7(End)]), [3]);
}

#[test]
fn a_ninth_open_run_ends_the_message_before_it() {
    use Form::Start;
    let batch: Vec<_> = (0..9).map(|stream| sysex8(Start, stream)).collect();
    assert_eq!(lens(&batch), [8, 1]);
}

#[test]
fn a_jr_clock_inside_a_flex_text_belongs_to_it() {
    let text = |form| {
        Ump::from(Message::Flex(
            G,
            Flex::Text {
                address: FlexAddress::Group,
                kind: FlexTextKind::Lyrics,
                form,
                bytes: [b'a'; 12],
            },
        ))
    };
    let clock = Ump::from(Message::Utility(tutti_ump::Utility::JrClock(
        tutti_ump::JrTicks::new(9),
    )));
    assert_eq!(lens(&[text(Form::Start), clock, text(Form::End)]), [3]);
}

#[test]
fn a_sysex8_run_is_closed_by_its_own_stream() {
    use Form::{Continue, End, Start};
    let batch = [sysex8(Start, 7), sysex8(Continue, 7), sysex8(End, 7)];
    assert_eq!(lens(&batch), [3]);
}

#[test]
fn a_utility_packet_inside_a_run_belongs_to_it_and_one_after_it_does_not() {
    use Form::{End, Start};
    let stamp = Ump::from(Message::Utility(tutti_ump::Utility::JrTimestamp(
        tutti_ump::JrTicks::new(5),
    )));
    let batch = [sysex7(Start), stamp, sysex7(End), stamp, note()];
    assert_eq!(lens(&batch), [3, 1, 1]);
}

#[test]
fn a_stream_text_is_one_message_from_start_to_end() {
    let batch = [
        name(Form::Start),
        name(Form::Continue),
        name(Form::End),
        name(Form::Complete),
    ];
    assert_eq!(lens(&batch), [3, 1]);
}

#[test]
fn a_flex_text_is_one_message_from_start_to_end() {
    let text = |form| {
        Ump::from(Message::Flex(
            G,
            Flex::Text {
                address: FlexAddress::Group,
                kind: FlexTextKind::Lyrics,
                form,
                bytes: [b'a'; 12],
            },
        ))
    };
    assert_eq!(
        lens(&[text(Form::Start), text(Form::End), text(Form::Complete)]),
        [2, 1]
    );
}

#[test]
fn a_mixed_data_chunk_is_its_header_and_the_payloads_it_declares() {
    let header = Ump::from(Message::Data128(
        G,
        Data128::MixedDataHeader(MixedDataHeader {
            mds_id: U4::new(3).unwrap(),
            chunk_size: MixedDataChunkSize::from_data_len(30).unwrap(),
            chunks: NonZeroU16::new(1),
            chunk: NonZeroU16::new(1),
            identity: MixedDataIdentity {
                manufacturer: ManufacturerId::new(0x41).unwrap(),
                device: 0,
                sub_id_1: 0,
                sub_id_2: 0,
            },
        }),
    ));
    let payload = Ump::from(Message::Data128(
        G,
        Data128::MixedDataPayload {
            mds_id: U4::new(3).unwrap(),
            bytes: [0; 14],
        },
    ));
    // 30 data bytes are 3 payload packets.
    let batch = [header, payload, payload, payload, payload, note()];
    assert_eq!(lens(&batch), [4, 1, 1]);
    assert_eq!(
        lens(&batch[..3]),
        [3],
        "a chunk the batch ends inside ends with it"
    );
}
