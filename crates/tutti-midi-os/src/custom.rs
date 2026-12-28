//! Connect a [`Client`](crate::Client) to something other than the system's MIDI.
//!
//! A *backend* is what a client talks to: a device library, a network transport, a virtual patch
//! bay, or an in-memory loopback for tests. Give [`Builder::custom`](crate::Builder::custom) a
//! function that makes one. The port list, events, queues, loss counts and closing then work as
//! they do on the built-in backends, which implement the same traits.
//!
//! You do not need this module to use the computer's MIDI ports.
//!
//! # Examples
//!
//! The smallest useful backend has one output port that keeps what is sent to it:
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
//! # The traits
//!
//! | Trait | What it is |
//! |---|---|
//! | [`ClientInterface`] | the connection: opens ports, may create a virtual Endpoint, reports [`Capabilities`](crate::Capabilities) |
//! | [`InputInterface`] | a port opened to receive |
//! | [`OutputInterface`] | a port opened to send |
//! | [`VirtualEndpointInterface`] | a virtual Endpoint the backend published |
//!
//! The client wraps what you return in [`Input`](crate::Input), [`Output`](crate::Output) and
//! [`VirtualEndpoint`](crate::VirtualEndpoint). Their `as_custom` methods give your own types back.
//!
//! The backend reaches the client through a [`Context`], and each input or output through its
//! sink, [`InputSink`] or [`OutputSink`].
//!
//! # What the crate does for a backend
//!
//! **The port list.** Give the whole list to [`Context::list`], or to [`Context::list_with`] from
//! several threads. The crate compares it with the last one and queues the
//! [`Event`](crate::Event)s, with [`Event::Ready`](crate::Event::Ready) after the first. A port
//! that goes away ends the inputs and outputs open on it with
//! [`Error::NotFound`](crate::Error::NotFound).
//!
//! **Checks before your code.** A call reaches the backend only if the client is open, the first
//! list is complete, and the port is listed and allows the direction. A backend that never lists
//! leaves every open at [`Error::NotReady`](crate::Error::NotReady).
//!
//! **Checks on packets.** `send` and `send_at` see only what the port can take. The crate refuses
//! an empty send, a packet the port's protocol does not use (M2-104 sections 3.2 and 3.3.1) and,
//! for a [byte stream](crate::Capabilities::is_byte_stream), a packet with no bytes (section 6.2).
//!
//! **Races with closing.** The port is noted as in use before you are asked to open it, so one that
//! disappears while you connect ends the handle. If the client closes while you open, the open
//! fails with [`Error::Closed`](crate::Error::Closed) and your object is released.
//!
//! **Queues and time.** The crate owns the queues and the clock, and counts what a full queue
//! refuses. The sink keeps an input's times from going backward or past the present, and counts a
//! packet the port does not take as lost.
//!
//! **After a close.** Sinks discard what is pushed, [`Context::list`], [`Context::notify`] and
//! [`Context::fail`] do nothing, and the notify function is dropped.
//!
//! **Releasing.** When the client closes, it calls `release` on every input and output still open,
//! then [`ClientInterface::close`] once. Dropping a handle calls `release` too, so you may see it
//! after a `close`, or twice. A panic there is caught and ends the client.
//!
//! A [`VirtualEndpointInterface`] may not leave its thread, so closing the client cannot release
//! it. Only its [`VirtualEndpoint`](crate::VirtualEndpoint), dropped or closed, does. The
//! [`OutputInterface`] given with it is released with the others.
//!
//! **Mistakes.** An error only the crate gives, returned by a backend, becomes an
//! [`Error::Os`](crate::Error::Os) that says so. So does a `WouldBlock` claiming all or more of the
//! packets. If `send` returns [`Error::Closed`](crate::Error::Closed), or `send_at` returns
//! `Disconnected`, the output is closed.
//!
//! # What a backend must do
//!
//! - Call [`Context::list`] until a first complete list has been given.
//! - Deliver with [`InputSink::push`], then call [`InputSink::notify`] once for the batch.
//! - Count what it could not deliver with [`InputSink::lose`] or [`OutputSink::lose`]. A loss is
//!   never silent.
//! - Report a failed input or output with its sink's `fail`, and a failed system with
//!   [`Context::fail`]. Then stop delivering to it. A failure is an error, never a panic.
//! - Release each system object when its handle is closed, released or dropped, and end its
//!   threads in [`ClientInterface::close`].
//! - End every wait within [`Settings::close_timeout`] (or
//!   [`start_timeout`](Settings::start_timeout), [`publish_timeout`](Settings::publish_timeout))
//!   with [`Error::timed_out`](crate::Error::timed_out).
//! - Never wait in `send` or `send_at`.
//!
//! # What a backend must not do
//!
//! - Do not hold a lock of your own while calling [`Context::list`], [`Context::notify`],
//!   [`Context::fail`] or a sink's `notify` or `fail`. They call the application, which may call
//!   the client. The function given to [`Context::list_with`] must not call the client either.
//! - Do not call the application's function any other way, or block a system thread that delivers.
//! - Do not keep a [`Context`] or a sink after the client has closed: they keep its state alive.
//! - Do not start a thread except with [`Context::spawn`], which catches a panic and gives the
//!   thread a [`Stop`].
//!
//! A panic in a trait method is not caught, except in `close` and `release`: it reaches the caller.
//!
//! # Errors
//!
//! A call naming a port that does not exist fails with
//! [`Error::NotFound`](crate::Error::NotFound). Return the [`Error`](crate::Error) variant that
//! says what happened, and build [`Error::Os`](crate::Error::Os) with
//! [`Error::from_os_call`](crate::Error::from_os_call).
//!
//! Never return `NotReady`, `WrongDirection`, `NotInProtocol`, `NoByteStreamForm` or
//! `InvalidInput`: only the crate gives those. A port that goes missing after a successful call
//! ends the handle instead.
//!
//! # A panic in the notify function
//!
//! The panic is caught, and ends what the call was for with
//! [`Error::Panicked`](crate::Error::Panicked), unless that already has another error.
//!
//! | Called by | Ends |
//! |---|---|
//! | [`Context::list`], [`list_with`](Context::list_with), [`notify`](Context::notify) | the client |
//! | [`Context::fail`] | nothing more: the client has ended |
//! | [`InputSink::notify`] | that input |
//! | [`InputSink::fail`], [`OutputSink::fail`] | nothing more: the handle has ended |
//!
//! # Wrapping a backend
//!
//! A backend can wrap another, to record or filter. Make the inner one inside the function given to
//! [`Builder::custom`](crate::Builder::custom), with the same [`Context`], and pass each open
//! request on. Both then deliver into one client.
//!
//! # Threads and the web
//!
//! A backend, a [`Context`] and the sinks are `Send` and `Sync`, and so are
//! [`Client`](crate::Client), [`Input`](crate::Input), [`Output`](crate::Output) and the halves of
//! a virtual Endpoint.
//!
//! On `wasm32-unknown-unknown` none of them need be, because a browser's objects cannot cross
//! threads. There [`Context::spawn`] returns [`Error::Unsupported`](crate::Error::Unsupported).

mod context;
mod interface;
mod listing;
mod open;
mod publish;
mod settings;
mod sinks;
mod thread;
mod wasm_not_send;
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
pub use wasm_not_send::WasmNotSend;
pub use wasm_not_send_sync::WasmNotSendSync;
