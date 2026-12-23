//! Plugging a backend of your own into a [`Client`](crate::Client).
//!
//! A backend is the connection to a MIDI system: a device library, a network transport, a virtual
//! patch bay, an in-memory loopback for tests. [`Builder::custom`](crate::Builder::custom) takes a
//! function that makes one, and the rest of the crate (the list of ports and its events, the
//! queues, the counts of what was lost, the function set with
//! [`Builder::notify`](crate::Builder::notify), closing and dropping) works on it as it does on the
//! operating system's own backends, which are written against these same traits.
//!
//! A backend is four kinds of object, each a trait:
//!
//! - [`ClientInterface`], the connection. It opens ports, may publish a virtual Endpoint, and
//!   reports its [`Capabilities`](crate::Capabilities).
//! - [`InputInterface`], a port opened for input, and [`OutputInterface`], a port opened for
//!   output. The client returns them wrapped in [`Input`](crate::Input) and
//!   [`Output`](crate::Output), and [`Client::as_custom`](crate::Client::as_custom),
//!   [`Input::as_custom`](crate::Input::as_custom) and
//!   [`Output::as_custom`](crate::Output::as_custom) give them back as the types the backend made.
//! - [`VirtualEndpointInterface`], a virtual Endpoint the backend published: the object that
//!   receives and ends it. It is the one interface that asks for neither `Send` nor `Sync`, because
//!   the system's Endpoint may be a main-thread object; the [`VirtualEndpoint`](crate::VirtualEndpoint)
//!   that holds it is neither `Send` nor `Sync` on any target. The backend gives it with an
//!   [`OutputInterface`], which sends and is `Send` and `Sync`, in a [`VirtualEndpointHandle`];
//!   what arrives goes to the [`InputSink`] of the [`Publish`] request, which is `Send`.
//!
//! The backend reaches the client's shared state through [`Context`], and each input or output
//! through its sink, [`InputSink`] or [`OutputSink`].
//!
//! # Threads and the web
//!
//! On every target but `wasm32-unknown-unknown` a backend, a [`Context`] and the sinks are `Send` and
//! `Sync` ([`CommonTraits`] asks for it through [`WasmNotSendSync`]), and so are [`Client`](crate::Client),
//! [`Input`](crate::Input), [`Output`](crate::Output) and the [`Sender`](crate::virtual_endpoint::Sender)
//! and [`Receiver`](crate::virtual_endpoint::Receiver) of a [`VirtualEndpoint`](crate::VirtualEndpoint),
//! which is neither on any target (see [`VirtualEndpointInterface`]).
//! On the web a browser's MIDI objects cannot cross threads, so a backend need be neither, those
//! types are neither, and [`Context::spawn`] is [`Error::Unsupported`](crate::Error::Unsupported).
//!
//! # What the crate does for a backend
//!
//! - It keeps the list of ports. A backend looks at its system and gives the whole list to
//!   [`Context::list`] (or, from several threads, [`Context::list_with`]); the crate compares it
//!   with the last, queues [`Event::Present`](crate::Event::Present) and
//!   [`Event::Gone`](crate::Event::Gone), queues [`Event::Ready`](crate::Event::Ready) after the
//!   first, and calls the function set with [`Builder::notify`](crate::Builder::notify). A port
//!   that goes away ends the inputs and outputs open on it with
//!   [`Error::NotFound`](crate::Error::NotFound).
//! - It checks a call before the backend sees it: that the client is open, that the first listing
//!   is complete (a backend that never lists leaves every open at
//!   [`Error::NotReady`](crate::Error::NotReady)), that the port is listed and that it allows the
//!   direction. It refuses a packet the port's Protocol does not use (message type 0x4 on
//!   `Some(Midi1)`, 0x2 on `Some(Midi2)`; M2-104 sections 3.2 and 3.3.1), a packet with no bytes
//!   where the backend reports [`Capabilities::is_byte_stream`](crate::Capabilities::is_byte_stream)
//!   (section 6.2), and an empty send, so `send` and `send_at` see only what the port can take.
//! - It records that the port is in use before the backend is asked to open it, so a port that
//!   disappears while the backend connects ends the input or output. If the client closes while the
//!   backend opens, the open fails with [`Error::Closed`](crate::Error::Closed) and the object the
//!   backend made is released.
//! - It owns the queues, which hold at most [`Settings::event_capacity`] items, and counts what
//!   they refuse. It keeps what [`Input`](crate::Input) promises: the instants of an input never
//!   go backward and are never later than the clock (the sink adjusts them to fit), and an input is
//!   given no packet its port does not take (the sink counts it lost). A port whose protocol is
//!   `None` takes every packet.
//! - It takes nothing after a close: the sinks of a closed input, or of a closed client, discard
//!   what is pushed, [`Context::list`], [`Context::notify`] and [`Context::fail`] do nothing, and
//!   the function set with `notify` is dropped.
//! - It owns the clock. Every instant is [`Context::now`] or an instant of that clock.
//! - When the client closes it calls [`release`](InputInterface::release) of every input and
//!   output still open and then [`ClientInterface::close`], once, so the system's objects are
//!   released and nothing is delivered to a client that is closed. A panic in either is caught and
//!   ends the client with [`Error::Panicked`](crate::Error::Panicked). Dropping an
//!   [`Input`](crate::Input), [`Output`](crate::Output) or
//!   [`VirtualEndpoint`](crate::VirtualEndpoint) calls `release` too, so a backend sees one after
//!   a `close`, or two. A [`VirtualEndpointInterface`] is the exception: it may not leave its
//!   thread, so the client closing cannot release it, and only the drop or `close` of its
//!   [`VirtualEndpoint`](crate::VirtualEndpoint) does. The [`OutputInterface`] given with it is
//!   released at the client's close as any other.
//! - It checks what a backend returns: an error that only this crate gives is the backend's
//!   mistake and becomes an [`Error::Os`](crate::Error::Os) that says so, and so does a
//!   `WouldBlock` that says all or more of the packets were taken. When `send` returns
//!   [`Error::Closed`](crate::Error::Closed) or `send_at` returns `Disconnected`, the output is
//!   closed, and its `error` returns `Closed` unless it already has another error.
//!
//! # What a backend must do
//!
//! - List the ports with [`Context::list`] until the first complete listing has been given: the
//!   client opens no port before it, and [`Event::Ready`](crate::Event::Ready) follows it.
//! - Deliver what an input receives with [`InputSink::push`], then [`InputSink::notify`] once for
//!   the batch. Count what it could not deliver ([`InputSink::lose`], [`OutputSink::lose`]): a loss
//!   is counted where it happens and is never silent.
//! - Report a failure of an input or output with its sink's `fail`, and of the whole system with
//!   [`Context::fail`]; each is then closed, so stop delivering to it. A failure is an error,
//!   never a panic.
//! - Release every operating system object when its input or output is closed, released or
//!   dropped, and end every thread the backend started when [`ClientInterface::close`] is called.
//! - Stay within the bounds the settings give: a wait ends within
//!   [`Settings::close_timeout`] (or [`start_timeout`](Settings::start_timeout),
//!   [`publish_timeout`](Settings::publish_timeout)) with [`Error::timed_out`](crate::Error::timed_out),
//!   and `send` and `send_at` never wait.
//!
//! # Errors
//!
//! A call that names a port that does not exist fails at the call with
//! [`Error::NotFound`](crate::Error::NotFound). A backend returns the variant of
//! [`Error`](crate::Error) that says what happened, and builds
//! [`Error::Os`](crate::Error::Os) for a failed call of its system with
//! [`Error::from_os_call`](crate::Error::from_os_call), keeping the system's own error as the source. It never returns
//! [`Error::NotReady`](crate::Error::NotReady), [`Error::WrongDirection`](crate::Error::WrongDirection),
//! [`Error::NotInProtocol`](crate::Error::NotInProtocol),
//! [`Error::NoByteStreamForm`](crate::Error::NoByteStreamForm) or
//! [`Error::InvalidInput`](crate::Error::InvalidInput): only the crate gives those, and one a
//! backend returns is reported as the backend's mistake. A port that goes missing after a
//! successful call is not an error of the call: the input or output on it ends with
//! [`Error::NotFound`](crate::Error::NotFound).
//!
//! # A panic in the notify function
//!
//! A panic in the function set with [`Builder::notify`](crate::Builder::notify) is caught. It ends
//! what the call was for with [`Error::Panicked`](crate::Error::Panicked), unless that has already
//! ended with another error, which stays.
//!
//! | Called by | Ends |
//! |---|---|
//! | [`Context::list`], [`list_with`](Context::list_with), [`notify`](Context::notify) | the client |
//! | [`Context::fail`] | nothing more: the client ended on its error |
//! | [`InputSink::notify`] | that input |
//! | [`InputSink::fail`], [`OutputSink::fail`] | nothing more: the handle ended on its error |
//!
//! # What a backend must not do
//!
//! - Hold a lock of its own while it calls [`Context::list`], [`Context::notify`],
//!   [`Context::fail`] or a sink's `notify` or `fail`: they call the application's function, which
//!   must be free to call the client. [`Context::list_with`] orders the look at the system and the
//!   update without holding one; its `list_ports` must not call the client.
//! - Call the application's function any other way, block in `send` or `send_at`, or block a
//!   thread of the system's that delivers.
//! - Keep a [`Context`] or a sink after the client has closed. They keep the shared state alive,
//!   though not the function set with `notify`, so the backend drops them when it ends.
//! - Start a thread except with [`Context::spawn`], which catches a panic, ends the client with
//!   [`Error::Panicked`](crate::Error::Panicked) and gives the body a [`Stop`]. A panic in a method
//!   of the traits is not caught: it unwinds into the caller, except in `close` and `release`.
//!
//! # Wrapping a backend
//!
//! A backend that wraps another (one that records, filters or forwards) is given a [`Context`]
//! and passes the same `Context` through to the one it wraps, and the request it is given to the
//! wrapped open calls: both then deliver into the one client, and the wrapper adds its behaviour
//! around the calls. The wrapped backend is made inside the function given to
//! [`Builder::custom`](crate::Builder::custom), from the `Context` that function receives.
//!
//! # Examples
//!
//! A backend with one output port that keeps what is sent to it:
//!
//! ```
//! use std::sync::{Arc, Mutex};
//!
//! use tutti_midi_os::custom::{
//!     ClientInterface, InputHandle, Listing, OpenInput, OpenOutput, OutputHandle,
//!     OutputInterface,
//! };
//! use tutti_midi_os::tutti_ump::Ump;
//! use tutti_midi_os::tutti_ump::discovery::Protocols;
//! use tutti_midi_os::tutti_ump::stream::Protocol;
//! use tutti_midi_os::{Builder, Error, Event, OsPortIdentity, Port, PortDirection, PortId};
//!
//! /// The connection: one output port, which keeps what it is sent.
//! #[derive(Debug)]
//! struct Store {
//!     sent: Arc<Mutex<Vec<Ump>>>,
//! }
//!
//! /// The port, opened.
//! #[derive(Debug)]
//! struct Opened {
//!     sent: Arc<Mutex<Vec<Ump>>>,
//! }
//!
//! impl ClientInterface for Store {
//!     fn open_input(&self, _request: OpenInput<'_>) -> Result<InputHandle, Error> {
//!         Err(Error::Unsupported("the store has no input"))
//!     }
//!
//!     fn open_output(&self, _request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
//!         Ok(Opened { sent: Arc::clone(&self.sent) }.into())
//!     }
//! }
//!
//! impl OutputInterface for Opened {
//!     fn send(&self, packets: &[Ump]) -> Result<(), Error> {
//!         self.sent.lock().unwrap().extend_from_slice(packets);
//!         Ok(())
//!     }
//!
//!     fn close(&self) -> Result<(), Error> {
//!         Ok(())
//!     }
//! }
//!
//! # fn main() -> Result<(), Error> {
//! let sent = Arc::new(Mutex::new(Vec::new()));
//! let client = Builder::new()
//!     .custom({
//!         let sent = Arc::clone(&sent);
//!         move |context| {
//!             // The first listing: its port, then `Ready`.
//!             let port = Port::new(
//!                 PortId::from(1),
//!                 OsPortIdentity::Other("store".into()),
//!                 "Store",
//!                 PortDirection::Output,
//!             )
//!             .with_protocols(Protocols::Midi1)
//!             .with_protocol(Protocol::Midi1);
//!             context.list(Listing::new(vec![port]));
//!             Ok(Store { sent })
//!         }
//!     })
//!     .open()?;
//!
//! assert!(matches!(client.next_event(), Some(Event::Present(_))));
//! assert!(matches!(client.next_event(), Some(Event::Ready)));
//!
//! let output = client.open_output(PortId::from(1))?;
//! output.send(&[Ump::masked([0x2090_3C64, 0, 0, 0])])?;
//! assert_eq!(sent.lock().unwrap().len(), 1);
//! assert!(output.as_custom::<Opened>().is_some());
//! # Ok(())
//! # }
//! ```

mod context;
mod interface;
mod listing;
mod open;
mod publish;
mod settings;
mod sinks;
mod thread;
mod wasm_not_send_sync;

pub use context::Context;
pub use interface::{
    ClientInterface, CommonTraits, InputHandle, InputInterface, OutputHandle, OutputInterface,
    VirtualEndpointInterface,
};
pub use listing::Listing;
pub use open::{OpenInput, OpenOutput};
pub use publish::{Publish, VirtualEndpointHandle};
pub use settings::Settings;
pub use sinks::{InputSink, OutputSink};
pub use thread::{SpawnedThread, Stop};
pub use wasm_not_send_sync::WasmNotSendSync;
