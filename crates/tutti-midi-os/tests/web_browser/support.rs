//! What the cases share: the device, the spy on the browser's ports, the hook's signal and the
//! helpers that make a client and its packets.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use js_sys::{Function, Promise};
use tutti_midi_os::tutti_ump::midi1::channel_voice::{self, NoteNumber};
use tutti_midi_os::tutti_ump::midi1::{MidiChannel, U7};
use tutti_midi_os::tutti_ump::{Form, Group, Message, Ump, sysex7};
use tutti_midi_os::{Arrival, Backend, Builder, Client, Input, Output, Port, PortDirection};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// A bound that only guards a hang: what a case waits for comes at once.
pub(crate) const HANG_GUARD_MS: u32 = 30_000;

thread_local! {
    /// Whether a case that uses the device is running.
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

/// The device, used by one case at a time: the runner starts every async case at once on the one
/// page, and what a case sends to the pair comes back at the input of any other.
pub(crate) struct Device;

impl Device {
    /// Waits until no other case has the device, and takes it.
    pub(crate) async fn take() -> Self {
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

/// A spy on the browser's own `MIDIPort.open`, `MIDIPort.close` and
/// `EventTarget.removeEventListener`, which calls the real ones and notes each call and each
/// promise that ends. It tests this crate by what the crate asks the browser for and what state the
/// browser's ports end in; nothing of the crate is replaced. One case has it at a time (the device
/// lock).
pub(crate) struct Spy {
    object: JsValue,
}

impl Spy {
    pub(crate) fn install() -> Self {
        let make = Function::new_no_args(
            "
            const log = [];
            const pending = [];
            const ports = new Set();
            const portProto = MIDIPort.prototype;
            const original = { open: portProto.open, close: portProto.close };
            const originalRemove = EventTarget.prototype.removeEventListener;
            for (const name of ['open', 'close']) {
                portProto[name] = function () {
                    if (this instanceof MIDIInput) { ports.add(this); log.push(name + ' call'); }
                    const promise = original[name].apply(this, arguments);
                    if (this instanceof MIDIInput) {
                        const note = () => log.push(name + ' finished');
                        pending.push(promise.then(note, note));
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
                // stop coming and every promise has finished.
                quiet: async () => {
                    for (;;) {
                        const seen = log.length;
                        await Promise.allSettled(pending);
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

    pub(crate) fn call(&self, name: &str) -> JsValue {
        let function: Function = js_sys::Reflect::get(&self.object, &name.into())
            .expect("a spy function")
            .unchecked_into();
        function.call0(&self.object).expect("the spy answers")
    }

    /// What the crate asked of the browser so far, in order.
    pub(crate) fn events(&self) -> Vec<String> {
        js_sys::Array::from(&self.call("events"))
            .iter()
            .filter_map(|event| event.as_string())
            .collect()
    }

    /// The `connection` of each input port the crate touched.
    pub(crate) fn states(&self) -> Vec<String> {
        js_sys::Array::from(&self.call("states"))
            .iter()
            .filter_map(|state| state.as_string())
            .collect()
    }

    /// Waits until the crate and the browser have nothing more to say to each other.
    pub(crate) async fn quiet(&self) {
        JsFuture::from(Promise::from(self.call("quiet")))
            .await
            .expect("the spy resolves");
    }

    /// Waits until the crate has made the call `event` (a `"open call"`).
    pub(crate) async fn wait_for_call(&self, event: &str) {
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
pub(crate) struct Signal {
    fired: Rc<Cell<bool>>,
    resolve: Rc<RefCell<Option<Function>>>,
}

impl Signal {
    pub(crate) fn new() -> Self {
        Self {
            fired: Rc::new(Cell::new(false)),
            resolve: Rc::new(RefCell::new(None)),
        }
    }

    /// The hook: remember that something may be waiting, and wake a case that is.
    pub(crate) fn hook(&self) -> impl Fn() + 'static {
        let signal = self.clone();
        move || {
            signal.fired.set(true);
            if let Some(resolve) = signal.resolve.borrow_mut().take() {
                let _ = resolve.call0(&JsValue::UNDEFINED);
            }
        }
    }

    /// Waits for the hook to have been called since the last wait, for at most the hang guard.
    pub(crate) async fn wait(&self) {
        assert!(
            self.wait_up_to(HANG_GUARD_MS).await,
            "the hook is called within the hang guard"
        );
    }

    /// Waits for the hook to have been called since the last wait, for at most `ms` milliseconds.
    /// Returns whether it was.
    pub(crate) async fn wait_up_to(&self, ms: u32) -> bool {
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
            .expect("the race resolves");
        self.resolve.borrow_mut().take();
        self.fired.replace(false)
    }
}

/// A client on Web MIDI whose access is asked for with `sysex`, and the hook's signal. It waits for
/// the browser's answer, which is the first call of the hook.
pub(crate) async fn opened(sysex: bool) -> (Client, Signal) {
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
pub(crate) fn marker() -> Ump {
    note_on(127)
}

/// The next arrival of `input` that is not the marker, waiting for the hook while there is none.
pub(crate) async fn arrival(input: &Input, signal: &Signal) -> Arrival {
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
pub(crate) async fn input_reads(input: &Input, output: &Output, signal: &Signal, which: &str) {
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
pub(crate) fn through(client: &Client) -> (Port, Port) {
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
pub(crate) fn note_on(key: u32) -> Ump {
    let note = NoteNumber::new(u8::try_from(key).expect("a key")).expect("a note number");
    let velocity = U7::new(64).expect("seven bits");
    let voice = channel_voice::Message::note_on(note, velocity);
    Ump::from(Message::midi1(MidiChannel::MIN, voice))
}

/// A complete System Exclusive message of one packet, carrying `data` (up to six bytes).
pub(crate) fn sysex(data: &[u8]) -> Ump {
    let packet = sysex7::Packet::new(Form::Complete, data).expect("at most six seven-bit bytes");
    Ump::from(Message::SysEx7(Group::MIN, packet))
}
