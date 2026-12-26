//! What an output sends reaches the input of the pair, now and by time, and what is refused.

use tutti_midi_os::Error;
use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_os::tutti_ump::stream::Protocol;

use wasm_bindgen_test::wasm_bindgen_test;

use crate::support::*;

/// What an output sends comes back at the input of the pair, in order, as the UMP that was sent,
/// with times that do not run backward and are not after the read; a MIDI 2.0 packet is refused by
/// name.
#[wasm_bindgen_test]
async fn what_an_output_sends_arrives_at_the_input_in_order() {
    let _device = Device::take().await;
    let (client, signal) = opened(true).await;
    let (from, to) = through(&client);
    let input = client.open_input(from.id).expect("an input");
    let output = client.open_output(to.id).expect("an output");
    assert_eq!(input.protocol(), Some(Protocol::Midi1));
    input_reads(&input, &output, &signal, "call 1").await;
    output.send(&[note_on(60), note_on(61)]).expect("a send");
    output.send(&[note_on(62)]).expect("a send");
    let mut arrivals = Vec::new();
    for _ in 0..3 {
        arrivals.push(arrival(&input, &signal).await);
    }
    let read = client.now();
    assert_eq!(
        arrivals
            .iter()
            .map(|arrival| arrival.ump)
            .collect::<Vec<_>>(),
        [note_on(60), note_on(61), note_on(62)]
    );
    assert!(
        arrivals
            .windows(2)
            .all(|pair| pair[0].arrived_at <= pair[1].arrived_at)
    );
    assert!(arrivals.iter().all(|arrival| arrival.arrived_at <= read));
    assert!(matches!(
        output.send(&[Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0])]),
        Err(Error::NotInProtocol {
            index: 0,
            protocol: Protocol::Midi1
        })
    ));
    assert!(matches!(
        output.send(&[Ump::masked([0xD010_0000, 0x02FA_F080, 0, 0])]),
        Err(Error::NoByteStreamForm { index: 0 })
    ));
}

/// `send_at` hands the browser the time, so what is sent for a later time arrives after what is
/// sent for an earlier one, whatever order the calls came in.
#[wasm_bindgen_test]
async fn send_at_arrives_in_the_order_of_the_times() {
    let _device = Device::take().await;
    let (client, signal) = opened(true).await;
    let (from, to) = through(&client);
    let input = client.open_input(from.id).expect("an input");
    let output = client.open_output(to.id).expect("an output");
    input_reads(&input, &output, &signal, "call 2").await;
    let now = client.now();
    let later = now + std::time::Duration::from_millis(60);
    let sooner = now + std::time::Duration::from_millis(20);
    output.send_at(later, &[note_on(2)]).expect("scheduled");
    output.send_at(sooner, &[note_on(1)]).expect("scheduled");
    assert_eq!(output.scheduled(), 0, "the browser holds the packets");
    assert_eq!(arrival(&input, &signal).await.ump, note_on(1));
    assert_eq!(arrival(&input, &signal).await.ump, note_on(2));
}

/// A System Exclusive message goes out framed and comes back as the packet it was, when the access
/// was given System Exclusive; without it the browser refuses it and the output counts it lost.
#[wasm_bindgen_test]
async fn a_sysex_message_round_trips_with_sysex_and_is_counted_lost_without() {
    let _device = Device::take().await;
    let (client, signal) = opened(true).await;
    let (from, to) = through(&client);
    let input = client.open_input(from.id).expect("an input");
    let output = client.open_output(to.id).expect("an output");
    input_reads(&input, &output, &signal, "call 3").await;
    output.send(&[sysex(&[1, 2, 3])]).expect("a send");
    assert_eq!(arrival(&input, &signal).await.ump, sysex(&[1, 2, 3]));
    assert_eq!(output.unsent().lost, 0);

    let (client, _signal) = opened(false).await;
    let (_, to) = through(&client);
    let output = client.open_output(to.id).expect("an output");
    output
        .send(&[sysex(&[1, 2, 3])])
        .expect("the call is taken");
    assert_eq!(output.unsent().lost, 1, "the browser refused the message");
}

/// A call that names a port that does not exist, or the wrong direction, fails at the call.
#[wasm_bindgen_test]
async fn an_open_that_names_the_wrong_port_fails_at_the_call() {
    let _device = Device::take().await;
    let (client, _signal) = opened(true).await;
    let (from, to) = through(&client);
    assert!(matches!(
        client.open_input(to.id),
        Err(Error::WrongDirection { .. })
    ));
    assert!(matches!(
        client.open_output(from.id),
        Err(Error::WrongDirection { .. })
    ));
    assert!(matches!(
        client.open_input(tutti_midi_os::PortId::from(999)),
        Err(Error::NotFound(_))
    ));
}

/// A packet of Type 0x4 on a `send_at` to a MIDI 1.0 port is counted refused at the call, and the
/// call is otherwise taken.
#[wasm_bindgen_test]
async fn a_midi2_packet_on_a_send_at_is_counted_refused() {
    let _device = Device::take().await;
    let (client, _signal) = opened(true).await;
    let (_, to) = through(&client);
    let output = client.open_output(to.id).expect("an output");
    let midi2 = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    output
        .send_at(client.now(), &[midi2])
        .expect("the call is taken");
    assert_eq!(output.unsent().refused, 1);
}
