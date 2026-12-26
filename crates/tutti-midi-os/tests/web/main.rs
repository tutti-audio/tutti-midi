//! The Web MIDI backend, as far as a page can take it without a MIDI device or a user to ask.
//!
//! These run under node through `wasm-bindgen-test-runner`, which has no Web MIDI: the browser's
//! own answer is the genuine "no `requestMIDIAccess`", and what a browser would reject with is
//! given by a stand-in for `navigator.requestMIDIAccess` that rejects with the named
//! `DOMException`. Nothing here grants access: a granted `MIDIAccess` is the browser's object and
//! cannot be made in node. What a granted access does (the listing, opening, sending, the
//! listeners) runs in headless Chrome in `tests/web_browser`. A node without a global `navigator`
//! (before node 21) is given one for the length of a test.
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Function, Promise, Reflect};
use tutti_midi_os::{Backend, Builder, Error, PortId, Unavailable};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::wasm_bindgen_test;

/// A hook that resolves a promise when it is called, and the promise.
fn wake() -> (Promise, impl Fn() + 'static) {
    let resolve: Rc<RefCell<Option<Function>>> = Rc::new(RefCell::new(None));
    let stored = Rc::clone(&resolve);
    let promise = Promise::new(&mut move |resolver, _| {
        *stored.borrow_mut() = Some(resolver);
    });
    let hook = move || {
        if let Some(resolve) = resolve.borrow().as_ref() {
            let _ = resolve.call0(&JsValue::UNDEFINED);
        }
    };
    (promise, hook)
}

/// Opens a client on Web MIDI and waits for the hook, which the end of the client calls.
async fn ended_client() -> tutti_midi_os::Client {
    let (woken, hook) = wake();
    let client = Builder::new()
        .backend(Backend::WebMidi)
        .notify(hook)
        .open()
        .expect("open returns at once");
    JsFuture::from(woken).await.expect("the hook was called");
    client
}

/// Puts `requestMIDIAccess` on the page's `navigator` for the length of a call, rejecting with a
/// `DOMException` named `name`; the one it replaced comes back after.
async fn with_rejection<T>(name: &str, body: impl std::future::Future<Output = T>) -> T {
    let global = js_sys::global();
    let existing = Reflect::get(&global, &"navigator".into())
        .ok()
        .filter(JsValue::is_object);
    let navigator = existing.clone().unwrap_or_else(|| {
        let made: JsValue = js_sys::Object::new().into();
        Reflect::set(&global, &"navigator".into(), &made).expect("a navigator is set");
        made
    });
    let message = format!("new DOMException('refused', '{name}')");
    let reject: Function = Function::new_no_args(&format!("return Promise.reject({message});"));
    let previous = Reflect::get(&navigator, &"requestMIDIAccess".into()).ok();
    Reflect::set(&navigator, &"requestMIDIAccess".into(), &reject).expect("set on the navigator");
    let result = body.await;
    if existing.is_none() {
        // The page had no navigator: the one made for the call goes with it.
        Reflect::delete_property(
            global.unchecked_ref::<js_sys::Object>(),
            &"navigator".into(),
        )
        .expect("the navigator is removed");
        return result;
    }
    match previous {
        Some(previous) if !previous.is_undefined() => {
            Reflect::set(&navigator, &"requestMIDIAccess".into(), &previous).expect("restored");
        }
        _ => {
            Reflect::delete_property(
                navigator.unchecked_ref::<js_sys::Object>(),
                &"requestMIDIAccess".into(),
            )
            .expect("removed");
        }
    }
    result
}

/// The one backend a page has is Web MIDI.
#[wasm_bindgen_test]
fn web_midi_is_the_backend_of_a_page() {
    assert_eq!(Backend::available(), [Backend::WebMidi]);
}

/// A page whose browser has no `navigator.requestMIDIAccess` (node has none) ends the client with
/// `Unavailable(WebMidiMissing)`, calls the hook, and is closed.
#[wasm_bindgen_test]
async fn a_page_without_web_midi_is_unavailable() {
    let client = ended_client().await;
    assert!(matches!(
        client.error(),
        Some(Error::Unavailable(Unavailable::WebMidiMissing))
    ));
    assert!(client.is_closed());
    assert!(client.ports().is_empty());
}

/// A browser that rejects with `NotAllowedError` or `SecurityError` is `PermissionDenied`.
#[wasm_bindgen_test]
async fn a_refusal_of_the_user_or_the_page_is_denied() {
    for name in ["NotAllowedError", "SecurityError"] {
        let client = with_rejection(name, ended_client()).await;
        assert!(
            matches!(client.error(), Some(Error::PermissionDenied)),
            "{name}"
        );
        assert!(client.is_closed());
    }
}

/// A browser that rejects with any other name (`NotSupportedError`, which the Web MIDI text gives
/// for what the others do not cover, or `AbortError`) is an `Os` error naming the call.
#[wasm_bindgen_test]
async fn the_other_rejections_are_an_os_error() {
    for name in ["NotSupportedError", "AbortError"] {
        let client = with_rejection(name, ended_client()).await;
        assert!(
            matches!(
                client.error(),
                Some(Error::Os {
                    call: "requestMIDIAccess",
                    ..
                })
            ),
            "{name}"
        );
    }
}

/// A client that was not given access reads silence: no ports, no events, and a call that names a
/// port that does not exist fails at the call.
#[wasm_bindgen_test]
async fn a_client_that_ended_lists_nothing_and_refuses_an_open_by_name() {
    let client = ended_client().await;
    assert!(client.next_event().is_none());
    // The client ended, so the call is refused as closed, before any port is looked up.
    assert!(matches!(
        client.open_input(PortId::from(0)),
        Err(Error::Closed)
    ));
}
