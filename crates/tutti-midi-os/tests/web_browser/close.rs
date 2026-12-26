//! The closing of inputs and outputs, and the opens that race a close.

use tutti_midi_os::Output;

use wasm_bindgen_test::wasm_bindgen_test;

use crate::support::*;

/// Two inputs on one port both read what is sent. Closing the first takes its listener off and
/// leaves the port to the second; closing the last closes the port, and an input opened after that
/// reads again.
#[wasm_bindgen_test]
async fn an_input_closes_its_listener_and_the_port_with_its_last_handle() {
    let _device = Device::take().await;
    let (client, signal) = opened(true).await;
    let (from, to) = through(&client);
    let output = client.open_output(to.id).expect("an output");
    let first = client.open_input(from.id).expect("an input");
    let second = client.open_input(from.id).expect("a second input");
    input_reads(&first, &output, &signal, "call 4").await;
    input_reads(&second, &output, &signal, "call 5").await;
    output.send(&[note_on(1)]).expect("a send");
    assert_eq!(arrival(&first, &signal).await.ump, note_on(1));
    assert_eq!(arrival(&second, &signal).await.ump, note_on(1));
    first.close().expect("a close");
    output.send(&[note_on(2)]).expect("a send");
    assert_eq!(arrival(&second, &signal).await.ump, note_on(2));
    second.close().expect("a close");
    let again = client
        .open_input(from.id)
        .expect("an input after the port closed");
    input_reads(&again, &output, &signal, "call 6").await;
    output.send(&[note_on(3)]).expect("a send");
    assert_eq!(arrival(&again, &signal).await.ump, note_on(3));
}

/// Closing an output returns at once and leaves the port to the page: another output on the same
/// port goes on sending.
#[wasm_bindgen_test]
async fn closing_an_output_leaves_the_port_open() {
    let _device = Device::take().await;
    let (client, signal) = opened(true).await;
    let (from, to) = through(&client);
    let input = client.open_input(from.id).expect("an input");
    let first: Output = client.open_output(to.id).expect("an output");
    let second = client.open_output(to.id).expect("a second output");
    input_reads(&input, &first, &signal, "call 7").await;
    first.close().expect("a close that has nothing to wait for");
    second.send(&[note_on(7)]).expect("a send");
    assert_eq!(arrival(&input, &signal).await.ump, note_on(7));
}

/// The last handle to close an input closes the port for real: the browser's own `connection` of
/// the port reads `closed` once the crate and the browser are done, and the listener was taken off
/// first.
#[wasm_bindgen_test]
async fn the_last_handle_closes_the_port_for_real() {
    let _device = Device::take().await;
    let spy = Spy::install();
    let (client, signal) = opened(true).await;
    let (from, to) = through(&client);
    let output = client.open_output(to.id).expect("an output");
    let input = client.open_input(from.id).expect("an input");
    input_reads(&input, &output, &signal, "the input").await;
    assert_eq!(spy.states(), ["open"]);
    input.close().expect("a close");
    spy.quiet().await;
    assert_eq!(spy.states(), ["closed"]);
    let events = spy.events();
    let remove = events
        .iter()
        .position(|event| event == "remove midimessage");
    let close = events.iter().position(|event| event == "close call");
    assert!(
        remove < close,
        "the listener goes before the port closes: {events:?}"
    );
}

/// A handle that lets go before the task that opens its port has run opens nothing, and leaves the
/// port closed.
#[wasm_bindgen_test]
async fn an_input_dropped_before_its_port_is_asked_to_open_opens_nothing() {
    let _device = Device::take().await;
    let spy = Spy::install();
    let (client, _signal) = opened(true).await;
    let (from, _) = through(&client);
    let input = client.open_input(from.id).expect("an input");
    drop(input);
    spy.quiet().await;
    let events = spy.events();
    assert!(
        !events.iter().any(|event| event == "open call"),
        "{events:?}"
    );
    assert!(
        spy.states().iter().all(|state| state != "open"),
        "{:?}",
        spy.states()
    );
}

/// A handle that lets go while the browser is opening its port has the port closed after the open
/// is done, so the close it asked for first is not undone by it.
#[wasm_bindgen_test]
async fn an_input_closed_while_its_port_opens_leaves_the_port_closed() {
    let _device = Device::take().await;
    let spy = Spy::install();
    let (client, _signal) = opened(true).await;
    let (from, _) = through(&client);
    let input = client.open_input(from.id).expect("an input");
    spy.wait_for_call("open call").await;
    drop(input);
    spy.quiet().await;
    assert_eq!(spy.states(), ["closed"], "{:?}", spy.events());
    let events = spy.events();
    let finished = events
        .iter()
        .position(|event| event == "open finished")
        .expect("the open finished");
    assert!(
        events[finished..].iter().any(|event| event == "close call"),
        "a close follows the open that finished: {events:?}"
    );
}

/// Every handle opened while the close of its port is going waits for it: the opens come after the
/// close has finished, and all of the handles read.
#[wasm_bindgen_test]
async fn every_input_opened_during_a_close_waits_for_it() {
    let _device = Device::take().await;
    let spy = Spy::install();
    let (client, signal) = opened(true).await;
    let (from, to) = through(&client);
    let output = client.open_output(to.id).expect("an output");
    let first = client.open_input(from.id).expect("an input");
    input_reads(&first, &output, &signal, "the first").await;
    first.close().expect("a close");
    let second = client.open_input(from.id).expect("a second input");
    let third = client.open_input(from.id).expect("a third input");
    input_reads(&second, &output, &signal, "the second").await;
    input_reads(&third, &output, &signal, "the third").await;
    let events = spy.events();
    let finished = events
        .iter()
        .position(|event| event == "close finished")
        .expect("the close finished");
    let opens: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, event)| *event == "open call")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(opens.len(), 3, "{events:?}");
    assert!(
        opens[1..].iter().all(|at| *at > finished),
        "both later opens follow the close: {events:?}"
    );
    second.close().expect("a close");
    third.close().expect("a close");
    spy.quiet().await;
    assert_eq!(spy.states(), ["closed"]);
}
