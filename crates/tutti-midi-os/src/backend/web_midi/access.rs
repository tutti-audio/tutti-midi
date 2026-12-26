//! `navigator.requestMIDIAccess`, and what a browser's object is, read by name.

use js_sys::{Function, Promise, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{MidiAccess, MidiOptions, Performance};

use super::failure::open_failure;
use crate::{Error, Unavailable};

/// The name and message of what the browser threw or rejected with: a `DOMException`, or any
/// object.
pub(super) fn exception(value: &JsValue) -> (String, String) {
    let read = |key: &str| {
        Reflect::get(value, &JsValue::from_str(key))
            .ok()
            .and_then(|text| text.as_string())
            .unwrap_or_default()
    };
    (read("name"), read("message"))
}

/// The error a `requestMIDIAccess` that threw or rejected with `value` is.
pub(super) fn open_error(value: &JsValue) -> Error {
    let (name, message) = exception(value);
    open_failure(&name, &message)
}

/// Asks the browser for Web MIDI, with System Exclusive messages if `sysex`, and waits for the
/// page's event loop to answer it.
///
/// # Errors
///
/// [`Error::Unavailable`] where the page has no `navigator.requestMIDIAccess`, and what
/// [`open_failure`] makes of the exception the browser rejects with.
pub(super) async fn request(sysex: bool) -> Result<MidiAccess, Error> {
    let missing = || Error::Unavailable(Unavailable::WebMidiMissing);
    let navigator = Reflect::get(&js_sys::global(), &JsValue::from_str("navigator"))
        .ok()
        .filter(|navigator| navigator.is_object())
        .ok_or_else(missing)?;
    let function = Reflect::get(&navigator, &JsValue::from_str("requestMIDIAccess"))
        .ok()
        .and_then(|function| function.dyn_into::<Function>().ok())
        .ok_or_else(missing)?;
    let options = MidiOptions::new();
    options.set_sysex(sysex);
    // The call itself may throw: a page with no secure context, or a policy that forbids it.
    let promise = function
        .call1(&navigator, &options)
        .map_err(|thrown| open_error(&thrown))?;
    let access = JsFuture::from(Promise::resolve(&promise))
        .await
        .map_err(|rejected| open_error(&rejected))?;
    access.dyn_into::<MidiAccess>().map_err(|other| {
        Error::from_os_call(
            "requestMIDIAccess",
            None,
            std::io::Error::other(format!("resolved with {other:?}, not a MIDIAccess")),
        )
    })
}

/// `performance.now()`, in milliseconds, or `None` where the page has no `performance`.
pub(super) fn performance_now() -> Option<f64> {
    Reflect::get(&js_sys::global(), &JsValue::from_str("performance"))
        .ok()
        .and_then(|performance| performance.dyn_into::<Performance>().ok())
        .map(|performance| performance.now())
}
