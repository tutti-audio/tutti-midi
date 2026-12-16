//! The Web MIDI backend in headless Chrome, with the access granted.
//!
//! Run by `wasm-bindgen-test-runner` with a WebDriver: `CHROMEDRIVER` names a chromedriver of the
//! installed Chrome's version, and `webdriver.json` (beside `Cargo.toml`) starts Chrome headless with
//! its content settings allowing `midi` and `midi_sysex`, so `requestMIDIAccess` is granted without a
//! prompt:
//!
//! ```text
//! CHROMEDRIVER=/path/to/chromedriver CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
//!     cargo test -p tutti-midi-os --target wasm32-unknown-unknown --test web_browser
//! ```
//!
//! These cases take the granted path for real: the listing with its connected filter, `Ready`,
//! `open_input`, `open_output`, `send`, `send_at`, the removal of a listener and the closing of a port.
//! The device is the one the system gives Chrome: on Linux ALSA's `Midi Through` pair (its output
//! comes back at its input), which needs `snd-seq` loaded. A case that needs it fails by name where it
//! is missing. Nothing here plugs or unplugs a device, so the relist on `statechange` has not run.
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use js_sys::{Function, Promise};
use tutti_midi_os::tutti_ump::stream::Protocol;
use tutti_midi_os::tutti_ump::{Form, Ump};
use tutti_midi_os::{
    Arrival, Backend, Builder, Client, Error, Event, Input, OsPortIdentity, Output, Port,
    PortDirection,
};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

/// A bound that only guards a hang: what a case waits for comes at once.
const HANG_GUARD_MS: u32 = 30_000;

thread_local! {
    /// Whether a case that uses the device is running.
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

/// The device, held by one case at a time: the runner starts every async case at once on the one
/// page, and what a case sends to the pair comes back at the input of any other.
struct Device;

impl Device {
    /// Waits until no other case has the device, and takes it.
    async fn take() -> Self {
        while BUSY.with(Cell::get) {
            let tick = Promise::new(&mut |resolve, _| {
                let set_timeout = Function::new_with_args("resolve", "setTimeout(resolve, 5)");
                let _ = set_timeout.call1(&JsValue::UNDEFINED, &resolve);
            });
            JsFuture::from(tick).await.expect("a tick");
        }
        BUSY.with(|busy| busy.set(true));
        Self
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        BUSY.with(|busy| busy.set(false));
    }
}

/// A spy on the browser's own `MIDIPort.open`, `MIDIPort.close` and `EventTarget.removeEventListener`,
/// which calls the real ones and notes each call and each settling of a promise. It tests this crate by
/// what the crate asks the browser for and what state the browser's ports end in; nothing of the crate
/// is replaced. One case has it at a time (the device lock).
struct Spy {
    object: JsValue,
}

impl Spy {
    fn install() -> Self {
        let make = Function::new_no_args(
            "
            const log = [];
            const settling = [];
            const ports = new Set();
            const portProto = MIDIPort.prototype;
            const original = { open: portProto.open, close: portProto.close };
            const originalRemove = EventTarget.prototype.removeEventListener;
            for (const name of ['open', 'close']) {
                portProto[name] = function () {
                    if (this instanceof MIDIInput) { ports.add(this); log.push(name + ' call'); }
                    const promise = original[name].apply(this, arguments);
                    if (this instanceof MIDIInput) {
                        const note = () => log.push(name + ' settled');
                        settling.push(promise.then(note, note));
                    }
                    return promise;
                };
            }
            EventTarget.prototype.removeEventListener = function (type) {
                if (this instanceof MIDIInput && type === 'midimessage') log.push('remove midimessage');
                return originalRemove.apply(this, arguments);
            };
            return {
                events: () => log.slice(),
                states: () => [...ports].map((port) => port.connection),
                // Waits until what the crate asked of the browser has all come to its end: the calls
                // stop coming and every promise has settled.
                quiet: async () => {
                    for (;;) {
                        const seen = log.length;
                        await Promise.allSettled(settling);
                        await new Promise((resolve) => setTimeout(resolve, 0));
                        if (log.length === seen) return;
                    }
                },
                restore: () => {
                    portProto.open = original.open;
                    portProto.close = original.close;
                    EventTarget.prototype.removeEventListener = originalRemove;
                },
            };
            ",
        );
        Self {
            object: make.call0(&JsValue::UNDEFINED).expect("a spy"),
        }
    }

    fn call(&self, name: &str) -> JsValue {
        let function: Function = js_sys::Reflect::get(&self.object, &name.into())
            .expect("a spy function")
            .unchecked_into();
        function.call0(&self.object).expect("the spy answers")
    }

    /// What the crate asked of the browser so far, in order.
    fn events(&self) -> Vec<String> {
        js_sys::Array::from(&self.call("events"))
            .iter()
            .filter_map(|event| event.as_string())
            .collect()
    }

    /// The `connection` of each input port the crate touched.
    fn states(&self) -> Vec<String> {
        js_sys::Array::from(&self.call("states"))
            .iter()
            .filter_map(|state| state.as_string())
            .collect()
    }

    /// Waits until the crate and the browser have nothing more to say to each other.
    async fn quiet(&self) {
        JsFuture::from(Promise::from(self.call("quiet")))
            .await
            .expect("the spy settles");
    }

    /// Waits until the crate has made the call `event` (a `"open call"`).
    async fn until(&self, event: &str) {
        for _ in 0..1000 {
            if self.events().iter().any(|seen| seen == event) {
                return;
            }
            let tick = Promise::new(&mut |resolve, _| {
                let set_timeout = Function::new_with_args("resolve", "setTimeout(resolve, 1)");
                let _ = set_timeout.call1(&JsValue::UNDEFINED, &resolve);
            });
            JsFuture::from(tick).await.expect("a tick");
        }
        panic!("the crate makes the call {event} within the hang guard");
    }
}

impl Drop for Spy {
    fn drop(&mut self) {
        let _ = self.call("restore");
    }
}

/// What the client's hook sets, and what a case waits on.
#[derive(Clone)]
struct Signal {
    fired: Rc<Cell<bool>>,
    resolve: Rc<RefCell<Option<Function>>>,
}

impl Signal {
    fn new() -> Self {
        Self {
            fired: Rc::new(Cell::new(false)),
            resolve: Rc::new(RefCell::new(None)),
        }
    }

    /// The hook: remember that something may be waiting, and wake a case that is.
    fn hook(&self) -> impl Fn() + 'static {
        let signal = self.clone();
        move || {
            signal.fired.set(true);
            if let Some(resolve) = signal.resolve.borrow_mut().take() {
                let _ = resolve.call0(&JsValue::UNDEFINED);
            }
        }
    }

    /// Waits for the hook to have been called since the last wait, for at most the hang guard.
    async fn wait(&self) {
        assert!(
            self.wait_up_to(HANG_GUARD_MS).await,
            "the hook is called within the hang guard"
        );
    }

    /// Waits for the hook to have been called since the last wait, for at most `ms` milliseconds.
    /// Returns whether it was.
    async fn wait_up_to(&self, ms: u32) -> bool {
        if self.fired.replace(false) {
            return true;
        }
        let stored = Rc::clone(&self.resolve);
        let woken = Promise::new(&mut move |resolve, _| {
            *stored.borrow_mut() = Some(resolve);
        });
        let timer = Promise::new(&mut |resolve, _| {
            let set_timeout = Function::new_with_args("resolve, ms", "setTimeout(resolve, ms)");
            let _ = set_timeout.call2(&JsValue::UNDEFINED, &resolve, &JsValue::from(ms));
        });
        JsFuture::from(Promise::race(&js_sys::Array::of2(&woken, &timer)))
            .await
            .expect("the race settles");
        self.resolve.borrow_mut().take();
        self.fired.replace(false)
    }
}

/// A client on Web MIDI whose access is asked for with `sysex`, and the hook's signal. It waits for
/// the browser's answer, which is the first call of the hook.
async fn opened(sysex: bool) -> (Client, Signal) {
    let signal = Signal::new();
    let client = Builder::new()
        .backend(Backend::WebMidi)
        .sysex(sysex)
        .notify(signal.hook())
        .open()
        .expect("open returns at once");
    signal.wait().await;
    (client, signal)
}

/// The note a case sends to learn that an input reads: the browser opens a port after the call that
/// asked for it returns, and what is sent before is not read. A case never looks for this note.
fn marker() -> Ump {
    note_on(127)
}

/// The next arrival of `input` that is not the marker, waiting for the hook while there is none.
async fn arrival(input: &Input, signal: &Signal) -> Arrival {
    loop {
        match input.next_event() {
            Some(arrival) if arrival.ump == marker() => {}
            Some(arrival) => return arrival,
            None => signal.wait().await,
        }
    }
}

/// Sends the marker through `output` until `input` reads one: from then on the port is open and a
/// note sent is read.
async fn input_reads(input: &Input, output: &Output, signal: &Signal, which: &str) {
    for _ in 0..100 {
        if let Some(arrival) = input.next_event() {
            // The marker is the only note in flight.
            assert_eq!(arrival.ump, marker(), "a note arrived before any was sent");
            return;
        }
        output.send(&[marker()]).expect("a send");
        signal.wait_up_to(200).await;
    }
    panic!(
        "the input reads within the hang guard: {which}: {:?}",
        input.error()
    );
}

/// The ports of ALSA's `Midi Through` pair: the input and the output, which comes back at it.
fn through(client: &Client) -> (Port, Port) {
    let named = |direction| {
        client
            .ports()
            .into_iter()
            .find(|port| port.direction == direction && port.name.contains("Midi Through"))
            .expect("ALSA's Midi Through pair is listed (the kernel's snd-seq is loaded)")
    };
    (named(PortDirection::Input), named(PortDirection::Output))
}

/// A MIDI 1.0 Note On on Group 1 and Channel 1, as one UMP.
fn note_on(key: u32) -> Ump {
    Ump::masked([0x2090_0000 | (key << 8) | 0x40, 0, 0, 0])
}

/// A complete System Exclusive message of one packet, carrying `data` (up to six bytes).
fn sysex(data: &[u8]) -> Ump {
    let mut words = [
        0x3000_0000 | ((Form::Complete as u32) << 20) | ((data.len() as u32) << 16),
        0,
        0,
        0,
    ];
    for (at, byte) in data.iter().enumerate() {
        if at < 2 {
            words[0] |= u32::from(*byte) << (8 - 8 * at);
        } else {
            words[1] |= u32::from(*byte) << (24 - 8 * (at - 2));
        }
    }
    Ump::masked(words)
}

/// A browser that grants the access lists its ports, queues `Ready` after them, and leaves the client
/// open.
#[wasm_bindgen_test]
async fn a_granted_access_lists_its_ports_and_is_ready() {
    let _device = Device::take().await;
    let (client, _signal) = opened(true).await;
    assert!(client.error().is_none(), "{:?}", client.error());
    assert!(!client.is_closed());
    assert_eq!(client.backend(), Some(Backend::WebMidi));
    let mut present = 0;
    let mut ready = false;
    while let Some(event) = client.next_event() {
        match event {
            Event::Present(_) => {
                assert!(!ready, "a port is present before Ready");
                present += 1;
            }
            Event::Ready => ready = true,
            other => panic!("an event the first listing does not give: {other:?}"),
        }
    }
    assert!(ready);
    assert_eq!(present, client.ports().len());
}

/// What holds of every port Web MIDI lists: MIDI 1.0 in both facts, the browser's own id as the
/// identity, a name, and ids that are each its own.
#[wasm_bindgen_test]
async fn every_listed_port_is_midi1_under_its_web_midi_id() {
    let _device = Device::take().await;
    let (client, _signal) = opened(true).await;
    let ports = client.ports();
    assert!(
        !ports.is_empty(),
        "the system gives Chrome at least one port"
    );
    for port in &ports {
        assert_eq!(
            port.protocols,
            Some(tutti_midi_os::tutti_ump::discovery::Protocols::Midi1)
        );
        assert_eq!(port.protocol, Some(Protocol::Midi1));
        assert!(matches!(&port.identity, OsPortIdentity::WebMidi(id) if !id.is_empty()));
        assert!(!port.name.is_empty());
        assert!(port.endpoint.is_none());
    }
    let mut ids: Vec<_> = ports.iter().map(|port| port.id).collect();
    ids.sort_by_key(|id| u64::from(*id));
    ids.dedup();
    assert_eq!(ids.len(), ports.len(), "each port has an id of its own");
}

/// The capabilities say what the access was given: System Exclusive as asked, no endpoint to publish,
/// no MIDI 2.0.
#[wasm_bindgen_test]
async fn the_capabilities_are_what_the_access_was_given() {
    let _device = Device::take().await;
    let (with, _signal) = opened(true).await;
    let capabilities = with.capabilities();
    assert!(capabilities.sysex());
    assert!(
        !capabilities.virtual_endpoint() && !capabilities.midi2() && !capabilities.endpoint_info()
    );
    let (without, _signal) = opened(false).await;
    assert!(!without.capabilities().sysex());
}

/// What an output sends comes back at the input of the pair, in order, as the UMP that was sent,
/// with times that do not run backward and are not after the read; a MIDI 2.0 packet is refused by name.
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
    assert!(arrivals.windows(2).all(|pair| pair[0].at <= pair[1].at));
    assert!(arrivals.iter().all(|arrival| arrival.at <= read));
    assert!(matches!(
        output.send(&[Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0])]),
        Err(Error::NoMidi1Form { index: 0 })
    ));
}

/// `send_at` hands the browser the time, so what is sent for a later time arrives after what is sent for
/// an earlier one, whatever order the calls came in.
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

/// A System Exclusive message goes out framed and comes back as the packet it was, when the access was
/// given System Exclusive; without it the browser refuses it and the output counts it lost.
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

/// Two inputs on one port both read what is sent. Closing the first takes its listener off and leaves
/// the port to the second; closing the last closes the port, and an input opened after that reads
/// again.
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

/// Closing an output returns at once and leaves the port to the page: another output on the same port
/// goes on sending.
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

/// A packet with no MIDI 1.0 form on a `send_at` to a MIDI 1.0 port is counted refused at the call, and
/// the call is otherwise taken.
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

/// The last handle to close an input closes the port for real: the browser's own `connection` of the
/// port reads `closed` once the crate and the browser are done, and the listener was taken off first.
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

/// A handle that lets go before the task that opens its port has run opens nothing, and leaves the port
/// closed.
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

/// A handle that lets go while the browser is opening its port has the port closed after the open is
/// done, so the close it asked for first is not undone by it.
#[wasm_bindgen_test]
async fn an_input_closed_while_its_port_opens_leaves_the_port_closed() {
    let _device = Device::take().await;
    let spy = Spy::install();
    let (client, _signal) = opened(true).await;
    let (from, _) = through(&client);
    let input = client.open_input(from.id).expect("an input");
    spy.until("open call").await;
    drop(input);
    spy.quiet().await;
    assert_eq!(spy.states(), ["closed"], "{:?}", spy.events());
    let events = spy.events();
    let settled = events
        .iter()
        .position(|event| event == "open settled")
        .expect("the open settled");
    assert!(
        events[settled..].iter().any(|event| event == "close call"),
        "a close follows the open that settled: {events:?}"
    );
}

/// Every handle opened while the close of its port is going waits for it: the opens come after the close
/// has settled, and all of the handles read.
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
    let settled = events
        .iter()
        .position(|event| event == "close settled")
        .expect("the close settled");
    let opens: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, event)| *event == "open call")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(opens.len(), 3, "{events:?}");
    assert!(
        opens[1..].iter().all(|at| *at > settled),
        "both later opens follow the close: {events:?}"
    );
    second.close().expect("a close");
    third.close().expect("a close");
    spy.quiet().await;
    assert_eq!(spy.states(), ["closed"]);
}
