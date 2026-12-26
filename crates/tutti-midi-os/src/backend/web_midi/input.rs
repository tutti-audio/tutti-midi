//! An input: a listener on a `MIDIInput` fills the input's queue.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

use js_sys::Promise;
use tutti_ump::tutti_units::Losses;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Event, MidiInput, MidiMessageEvent};

use super::access::{exception, performance_now};
use super::open_ports::OpenPorts;
use super::time::{reading, stamp};
use crate::custom::{InputInterface, InputSink};
use crate::midi1::Reader;
use crate::pairing::{Arrivals, Pairing};
use crate::{Arrival, Error};

/// The event a `MIDIInput` fires for a message.
const MESSAGE: &str = "midimessage";

/// The backend half of an input: the listener on the port, and the port this crate opened. Closing
/// it, or dropping it, takes the listener off, so nothing more is delivered; the port is closed
/// with the last handle of the client open on it (one `MIDIPort` serves every handle), so the
/// device is let go: the port is this access's own object (each `requestMIDIAccess` gives its own),
/// and a system that cannot share a device would otherwise keep it busy.
pub(crate) struct WebInput {
    port: MidiInput,
    /// The `MIDIPort.id`, and how many handles of the client are open on ports.
    key: String,
    open: Rc<RefCell<OpenPorts<Promise>>>,
    listener: Closure<dyn FnMut(Event)>,
    /// Set when the handle lets go, and read by the task that opens the port.
    detached: Rc<Cell<bool>>,
}

impl fmt::Debug for WebInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebInput").finish_non_exhaustive()
    }
}

impl WebInput {
    /// Takes the listener off the port, and closes the port if no other handle is open on it. It
    /// does nothing the second time.
    fn detach(&self) {
        if !self.detached.replace(true) {
            // A listener that was not added is no error for `removeEventListener`.
            let _ = self.port.remove_event_listener_with_callback(
                MESSAGE,
                self.listener.as_ref().unchecked_ref(),
            );
            if self.open.borrow_mut().remove_handle(&self.key) {
                close_port(&self.open, &self.port, &self.key);
            }
        }
    }
}

/// Asks the browser to close `port`, and notes it closing until the browser says it has. A handle
/// opened meanwhile waits for that. The promise of `close` completes with the browser; a port that
/// is gone has nothing to close.
fn close_port(open: &Rc<RefCell<OpenPorts<Promise>>>, port: &MidiInput, key: &str) {
    let closed = port.close();
    let number = open.borrow_mut().start_close(key, closed.clone());
    let (open, key) = (Rc::clone(open), key.to_owned());
    spawn_local(async move {
        // However the close came out, it is over.
        let _ = JsFuture::from(closed).await;
        open.borrow_mut().finish_close(&key, number);
    });
}

impl InputInterface for WebInput {
    /// Takes the listener off the port, and closes the port with the last handle open on it. What
    /// arrived before is still to be read. The browser's `close` completes on its own and has
    /// nothing to wait for.
    fn close(&self) -> Result<(), Error> {
        self.detach();
        Ok(())
    }

    fn release(&self) {
        self.detach();
    }
}

impl Drop for WebInput {
    fn drop(&mut self) {
        self.detach();
    }
}

/// The pairing of `performance.now()` with the client's clock, read now.
fn pairing_now(sink: &InputSink) -> Option<Pairing> {
    Pairing::try_measure(|| sink.now(), || performance_now().map(reading).ok_or(())).ok()
}

/// Starts listening on `port`, delivering to `sink`: the port is opened, and the listener added
/// when it is, by a task of the page. What the port is sent before then is not read.
pub(super) fn open_input(
    port: MidiInput,
    open: Rc<RefCell<OpenPorts<Promise>>>,
    sink: InputSink,
) -> Result<WebInput, Error> {
    let mut reader = Reader::new();
    let mut arrivals = Arrivals::default();
    let delivery = sink.clone();
    let listener = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        // An input its application closed, or the client closed, takes nothing more.
        if delivery.is_closed() {
            return;
        }
        let Ok(message) = event.dyn_into::<MidiMessageEvent>() else {
            return;
        };
        let Ok(bytes) = message.data() else {
            delivery.lose(Losses::lost(1));
            return;
        };
        let now = delivery.now();
        // A `timeStamp` that is no positive finite number carries no time: the event is placed by when it
        // was seen.
        let at = match stamp(message.time_stamp()) {
            Some(stamp) => arrivals.arrival(stamp, now, || pairing_now(&delivery)),
            None => now,
        };
        let mut queued = false;
        reader.push(&bytes, |ump| {
            delivery.push(Arrival::new(ump, at));
            queued = true;
        });
        // An event holds one message: nothing of it carries over to the next.
        reader.end_of_message();
        if queued {
            delivery.notify();
        }
    });
    let key = port.id();
    let closing = open.borrow().closed_when(&key);
    open.borrow_mut().add_handle(&key);
    let detached = Rc::new(Cell::new(false));
    // A listener does not open the port: the port opens, after a close of it that is still going, and
    // a refusal (the port went away) ends the input when the browser says so. A handle that lets go
    // before the task runs opens nothing; one that lets go while the browser's `open` is pending has
    // the port closed once the `open` is done, when no other handle is open on it, since a `close`
    // issued first can be undone by an `open` that finishes after it.
    let task = OpenTask {
        port: port.clone(),
        key: key.clone(),
        open: Rc::clone(&open),
        detached: Rc::clone(&detached),
        listener: listener
            .as_ref()
            .unchecked_ref::<js_sys::Function>()
            .clone(),
        sink,
    };
    spawn_local(task.run(closing));
    Ok(WebInput {
        port,
        key,
        open,
        listener,
        detached,
    })
}

/// What opens the port of an input, after the close that was going.
struct OpenTask {
    port: MidiInput,
    key: String,
    open: Rc<RefCell<OpenPorts<Promise>>>,
    detached: Rc<Cell<bool>>,
    /// The listener, which is added once the port is open: Chrome opens a port by itself when a
    /// `midimessage` listener is added, and that open cannot be told from ours or waited for.
    listener: js_sys::Function,
    sink: InputSink,
}

impl OpenTask {
    /// Waits for `closing`, if the port was closing, then opens the port unless the handle has let
    /// go.
    async fn run(self, closing: Option<Promise>) {
        if let Some(closed) = closing {
            // Whatever the close came to, the port is asked to open after it.
            let _ = JsFuture::from(closed).await;
        }
        if self.detached.get() {
            return;
        }
        let opened = JsFuture::from(self.port.open()).await;
        if self.detached.get() {
            if self.open.borrow().count(&self.key) == 0 {
                // The handle let go while the browser opened the port: its close came first and may
                // have been undone by the open that finished after it.
                close_port(&self.open, &self.port, &self.key);
            }
            return;
        }
        let result = opened.and_then(|_| {
            self.port
                .add_event_listener_with_callback(MESSAGE, &self.listener)
        });
        if let Err(thrown) = result {
            let (name, message) = exception(&thrown);
            self.sink.fail(Error::from_os_call(
                "MIDIPort.open",
                None,
                std::io::Error::other(format!("{name}: {message}")),
            ));
        }
    }
}
