//! The web backend: the Web MIDI API (W3C Web MIDI API), through `web-sys`, as an implementation of
//! [`ClientInterface`](crate::custom::ClientInterface) and its handles, on the page's own thread.
//!
//! # Threads
//!
//! No thread is started and none is needed: every call and every callback runs on the thread the
//! browser runs the page on (a window, or a worker). The handles are neither `Send` nor `Sync`
//! ([`WasmNotSendSync`](crate::custom::WasmNotSendSync) asks for nothing here), and the
//! application's [`notify`](crate::Builder::notify) hook need only be `'static`.
//!
//! # Opening
//!
//! `open` returns at once and starts `navigator.requestMIDIAccess({ sysex })`, a promise the page's
//! event loop finishes. When it resolves, the ports are listed and
//! [`Event::Ready`](crate::Event::Ready) follows. When it rejects, the client ends with the error
//! ([`Client::error`](crate::Client::error), and the hook is called):
//!
//! - `NotAllowedError` and `SecurityError` are
//!   [`Error::PermissionDenied`](crate::Error::PermissionDenied): the user or the page's policy
//!   refused, and a page with no secure context.
//! - A browser with no `requestMIDIAccess` is [`Error::Unavailable`](crate::Error::Unavailable)
//!   with [`Unavailable::WebMidiMissing`](crate::Unavailable::WebMidiMissing).
//! - Any other `DOMException` (`AbortError` for a page that is closing, `InvalidStateError` for a
//!   system that raised errors, and `NotSupportedError`, which the Web MIDI text gives for what
//!   those do not cover) is an [`Error::Os`](crate::Error::Os) naming `requestMIDIAccess`, with
//!   the exception's name and message as its source.
//!
//! The access is asked for with [`Builder::sysex`](crate::Builder::sysex): without it the browser
//! refuses a System Exclusive message on a send, which the output counts lost.
//!
//! # Ports
//!
//! `MIDIAccess.inputs` are the input ports and `outputs` the output ports, each under its
//! `MIDIPort.id` ([`OsPortIdentity::WebMidi`](crate::OsPortIdentity)); an input and an output have
//! different ids. Only a `connected` port is listed. A `statechange` of the access lists them
//! again. Web MIDI carries MIDI 1.0 bytes and reports nothing else, so a port's
//! [`protocols`](crate::Port::protocols) and [`protocol`](crate::Port::protocol) are both
//! `Some(Midi1)`, and a packet of Type 0x4, or that has no bytes on a byte stream (M2-104 section
//! 6.2), is refused on a send and counted lost on a receive.
//!
//! # Messages
//!
//! A `midimessage` event holds one message, whose bytes go through the byte-stream reader into UMP
//! on Group 1. An output turns UMP back into bytes: a MIDI 1.0 Channel Voice or System message as
//! its status and data bytes, always with the status byte (Web MIDI's `send` takes no running
//! status), and a System Exclusive message joined from its SysEx7 packets, at most
//! [`Settings::sysex_capacity`](crate::custom::Settings::sysex_capacity) bytes.
//!
//! # Time
//!
//! A `DOMHighResTimeStamp` is milliseconds on `performance.now()`. An input's `timeStamp` is paired
//! with the client's clock once for several events; a `timeStamp` that is not a positive finite
//! number carries no time (the DOM promises none on every event), and the event is at the time the
//! callback ran. `send_at` hands the browser the time of `at` on `performance.now()`, paired afresh
//! for each call; `send` gives the browser no time, which it takes as now. The browser holds the
//! packets of `send_at` until their time and reports no delivery, so an output's `close` cannot
//! wait for them: it returns at once, and the page's event loop delivers what is due.
//!
//! # Virtual endpoints
//!
//! The web has none: `publish` is [`Error::Unsupported`](crate::Error::Unsupported), and
//! `Capabilities::has_virtual_endpoint` is `false`.

mod deliver;
mod failure;
mod names;
mod open_ports;
mod time;

#[cfg(web_backend)]
mod access;
#[cfg(web_backend)]
mod client;
#[cfg(web_backend)]
mod input;
#[cfg(web_backend)]
mod listing;
#[cfg(web_backend)]
mod output;

#[cfg(web_backend)]
pub(crate) use client::open;
