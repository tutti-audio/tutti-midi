//! `Ports` in a web page, under node through `wasm-bindgen-test-runner`: the steps are taken by
//! the timers of node, and `navigator.requestMIDIAccess` is a stand-in. They are unit tests to see
//! that the table of the thread's values is empty in the end.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use js_sys::{Function, Promise};
use tutti_midi_os::{Error, Unavailable};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::wasm_bindgen_test;

use crate::page_local::value_count;
use crate::{InputConfig, InputConnection, InputEvent, Ports};

/// Counts the timers that are set, as `timers`, and gives a promise of there being none.
///
/// Node ends, with success, once it has nothing to wait for, which a test that hangs brings
/// about. So one more timer, which is not counted, keeps it running and then fails it.
const COUNT_TIMERS: &str = "
    const real = { set: globalThis.setTimeout, clear: globalThis.clearTimeout };
    const pending = new Set();
    let waiting = [];
    const check = () => {
        if (pending.size === 0) waiting.splice(0).forEach((resolve) => resolve());
    };
    globalThis.setTimeout = (run, milliseconds) => {
        const id = real.set(() => { pending.delete(id); run(); check(); }, milliseconds);
        pending.add(id);
        return id;
    };
    globalThis.clearTimeout = (id) => { pending.delete(id); real.clear(id); check(); };
    const hangGuard = real.set(() => { throw new Error('a test hangs'); }, 20000);
    globalThis.timers = {
        real,
        hangGuard,
        count: () => pending.size,
        none: () => new Promise((resolve) => { waiting.push(resolve); check(); }),
    };
";

/// A `MIDIAccess` with one input, as `standIn`.
const GRANT_ACCESS: &str = "
    globalThis.MIDIInput = class extends EventTarget {
        constructor() {
            super();
            Object.assign(this, { id: 'keys', name: 'Keys', manufacturer: '', state: 'connected' });
            this.isClosed = false;
            this.listening = new Promise((resolve) => { this.resolveListening = resolve; });
        }
        open() { return Promise.resolve(this); }
        close() { this.isClosed = true; return Promise.resolve(this); }
        addEventListener(kind, listener) {
            super.addEventListener(kind, listener);
            this.resolveListening();
        }
    };
    globalThis.MIDIAccess = class extends EventTarget {
        constructor(input) {
            super();
            this.inputs = new Map([[input.id, input]]);
            this.outputs = new Map();
            this.sysexEnabled = false;
            this.onstatechange = null;
        }
    };
    globalThis.MIDIMessageEvent = class extends Event {
        constructor(data) { super('midimessage'); this.data = data; }
    };
    const input = new globalThis.MIDIInput();
    const access = new globalThis.MIDIAccess(input);
    globalThis.standIn = { input, access };
    navigator.requestMIDIAccess = () => Promise.resolve(access);
";

fn run(script: &str) -> JsValue {
    Function::new_no_args(script)
        .call0(&JsValue::UNDEFINED)
        .expect("the script runs")
}

async fn wait_for(script: &str) {
    let promise: Promise = run(script).unchecked_into();
    JsFuture::from(promise).await.expect("it is resolved");
}

/// Waits until the dropped ports are closed, which leaves no timer and no value of the thread,
/// and takes the stand-ins away.
async fn end_test() {
    wait_for("return globalThis.timers.none()").await;
    assert_eq!(run("return globalThis.timers.count()").as_f64(), Some(0.0));
    assert_eq!(value_count(), 0);
    remove_stand_ins();
}

/// Takes the stand-ins away again.
fn remove_stand_ins() {
    run("
        delete navigator.requestMIDIAccess;
        if (globalThis.timers) {
            globalThis.setTimeout = globalThis.timers.real.set;
            globalThis.clearTimeout = globalThis.timers.real.clear;
            globalThis.timers.real.clear(globalThis.timers.hangGuard);
            delete globalThis.timers;
        }
    ");
}

/// The events of a connection in a few words, each to be waited for. It cannot cross threads, so
/// the function that keeps it shows that it does not have to.
#[derive(Clone, Default)]
struct Events(Rc<RefCell<(VecDeque<String>, Option<Function>)>>);

impl Events {
    fn connect(&self, ports: &Ports) -> InputConnection {
        let events = self.clone();
        ports.connect_input(InputConfig::default(), move |event| {
            events.push(match event {
                InputEvent::Opened(port) => format!("opened {}", port.name),
                InputEvent::Received { packet, .. } => format!("{packet:?}"),
                InputEvent::Ended(error) => format!("ended: {error:?}"),
                event => format!("{event:?}"),
            });
        })
    }

    fn push(&self, event: String) {
        let resolve = {
            let mut kept = self.0.borrow_mut();
            kept.0.push_back(event);
            kept.1.take()
        };
        if let Some(resolve) = resolve {
            resolve.call0(&JsValue::UNDEFINED).expect("it resolves");
        }
    }

    fn is_empty(&self) -> bool {
        self.0.borrow().0.is_empty()
    }

    async fn next(&self) -> String {
        loop {
            if let Some(event) = self.0.borrow_mut().0.pop_front() {
                return event;
            }
            let came = Promise::new(&mut |resolve, _| self.0.borrow_mut().1 = Some(resolve));
            JsFuture::from(came).await.expect("it is resolved");
        }
    }
}

/// Node has no Web MIDI.
#[wasm_bindgen_test]
async fn a_page_without_web_midi_ends_the_connections() {
    run(COUNT_TIMERS);
    let ports = Ports::open().expect("open returns at once");
    let events = Events::default();
    let keys = events.connect(&ports);
    assert!(matches!(
        ports.ready().await,
        Err(Error::Unavailable(Unavailable::WebMidiMissing))
    ));
    assert_eq!(events.next().await, "ended: Unavailable(WebMidiMissing)");
    drop((keys, ports));
    end_test().await;
}

#[wasm_bindgen_test]
async fn a_refusal_ends_the_connections() {
    run("
        const refusal = () => Promise.reject(new DOMException('refused', 'NotAllowedError'));
        navigator.requestMIDIAccess = refusal;
    ");
    run(COUNT_TIMERS);
    let ports = Ports::open().expect("open returns at once");
    let events = Events::default();
    let keys = events.connect(&ports);
    assert!(matches!(ports.ready().await, Err(Error::PermissionDenied)));
    assert_eq!(events.next().await, "ended: PermissionDenied");
    drop((keys, ports));
    end_test().await;
}

#[wasm_bindgen_test]
async fn a_note_arrives_and_the_last_drop_leaves_no_timer() {
    run(GRANT_ACCESS);
    run(COUNT_TIMERS);
    let ports = Ports::open().expect("open returns at once");
    ports.ready().await.expect("access is granted");
    let events = Events::default();
    let keys = events.connect(&ports);
    // The port is listed, and nothing has been reported yet.
    assert!(events.is_empty());
    assert_eq!(events.next().await, "opened Keys");
    wait_for("return globalThis.standIn.input.listening").await;
    run("globalThis.standIn.input.dispatchEvent(
             new MIDIMessageEvent(new Uint8Array([0x90, 60, 100])));");
    // A MIDI 1.0 Note On of key 60, velocity 100.
    assert_eq!(events.next().await, "Ump(20903C64)");

    assert!(run("return globalThis.standIn.access.onstatechange").is_truthy());

    drop(keys);
    drop(ports);
    wait_for("return globalThis.timers.none()").await;
    assert_eq!(
        run("return globalThis.standIn.input.isClosed").as_bool(),
        Some(true)
    );
    // The client lets go of this when it is closed, so nothing keeps it.
    assert!(run("return globalThis.standIn.access.onstatechange").is_falsy());
    end_test().await;
}

/// What is asked while a step is running, here by the function that the step calls, has no timer
/// of the step's own to wait for.
#[wasm_bindgen_test]
async fn what_a_function_asks_for_during_a_step_is_done_after_it() {
    run(GRANT_ACCESS);
    run(COUNT_TIMERS);
    let ports = Ports::open().expect("open returns at once");
    ports.ready().await.expect("access is granted");
    let events = Events::default();
    let keys: Rc<RefCell<Option<InputConnection>>> = Rc::default();
    let (in_function, kept) = (events.clone(), Rc::clone(&keys));
    let mut has_reopened = false;
    let connection = ports.connect_input(InputConfig::default(), move |event| {
        match event {
            InputEvent::Opened(_) => {
                in_function.push("opened".to_owned());
                if !std::mem::replace(&mut has_reopened, true)
                    && let Some(keys) = &*kept.borrow()
                {
                    keys.reopen();
                }
            }
            InputEvent::Closed { .. } => in_function.push("closed".to_owned()),
            event => in_function.push(format!("{event:?}")),
        };
    });
    *keys.borrow_mut() = Some(connection);
    assert_eq!(events.next().await, "opened");
    assert_eq!(events.next().await, "closed");
    assert_eq!(events.next().await, "opened");

    let connection = keys.borrow_mut().take();
    drop((connection, ports));
    end_test().await;
}
