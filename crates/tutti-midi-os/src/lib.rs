//! The operating system's MIDI service as a Rust API: list the MIDI ports, read from an input,
//! write to an output, and publish a virtual UMP Endpoint.
//!
//! Packets are Universal MIDI Packets ([`Ump`](tutti_ump::Ump)), the packet format of MIDI 2.0,
//! on every platform. This crate has a backend for ALSA on Linux, Core MIDI on macOS 15 and later, Windows
//! MIDI Services and WinMM on Windows, and Web MIDI in the browser (`wasm32-unknown-unknown`). On
//! every other target [`Client::open`] returns [`Error::Unsupported`], so the same code compiles
//! everywhere.
//!
//! # Examples
//!
//! List the ports, then read the changes as they come:
//!
//! ```no_run
//! let client = tutti_midi_os::Client::open()?;
//! // The first listing is complete at `Event::Ready`; `next_event` never waits.
//! while let Some(event) = client.next_event() {
//!     println!("{event:?}");
//! }
//! # Ok::<(), tutti_midi_os::Error>(())
//! ```
//!
//! # Waiting for events
//!
//! Nothing in this crate waits for you: [`Client::next_event`], [`Input::next_event`] and the sends
//! return at once. [`Builder::notify`] sets a function the crate calls when something may be ready
//! to read, so a program waits the way it already waits. This program signals a channel from the
//! function, waits for [`Event::Ready`], opens the first input and reads it until it ends:
//!
//! ```no_run
//! use std::sync::mpsc;
//! use tutti_midi_os::{Builder, Event};
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     // One place for a wake-up: a signal sent while the program is busy waits for it.
//!     let (wake, woken) = mpsc::sync_channel(1);
//!     let client = Builder::new()
//!         // Called on whichever thread delivered, so it only signals.
//!         .notify(move || {
//!             let _ = wake.try_send(());
//!         })
//!         .open()?;
//!
//!     // The first listing is complete at `Ready`; the client may end before it.
//!     'start: loop {
//!         while let Some(event) = client.next_event() {
//!             if matches!(event, Event::Ready) {
//!                 break 'start;
//!             }
//!         }
//!         if let Some(error) = client.error() {
//!             return Err(error.into());
//!         }
//!         woken.recv()?;
//!     }
//!
//!     let port = client
//!         .ports()
//!         .into_iter()
//!         .find(|port| port.direction.is_input())
//!         .ok_or("no input port")?;
//!     let input = client.open_input(&port)?;
//!     loop {
//!         while let Some(arrival) = input.next_event() {
//!             println!("{:08x?} at {} us", arrival.ump.words(), arrival.arrived_at.as_micros());
//!         }
//!         if let Some(error) = input.error() {
//!             return Err(error.into());
//!         }
//!         if input.is_closed() {
//!             return Ok(());
//!         }
//!         woken.recv()?;
//!     }
//! }
//! ```
//!
//! An async program wakes a task from the function instead: the crate has no async API and no
//! dependency on an async runtime.
//!
//! # Backends
//!
//! A [`Backend`] is one of the operating system's MIDI interfaces. [`Builder::backend`] chooses
//! one of [`Backend::available`], and without a choice the first is used. A backend of your own
//! ([`Builder::custom`]) is the same kind of thing as the built-in ones: an implementation of the
//! traits of the [`custom`] module. A [`Client`] behaves the same on either, and
//! [`Client::capabilities`] says what its backend can do.
//!
//! | Target | Backend | [`Client::publish`] |
//! |---|---|---|
//! | Linux, alsa-lib 1.2.13 or newer at build time | ALSA's UMP sequencer | yes |
//! | macOS 15 and later | Core MIDI | yes |
//! | Windows | Windows MIDI Services and WinMM, chosen at run time | no |
//! | `wasm32-unknown-unknown` | Web MIDI | no |
//!
//! On macOS 15 and later the system discovers UMP Endpoints, Function Blocks and MIDI-CI devices itself
//! and the backend reads what it found; it never sends UMP Stream discovery.
//!
//! Linux needs `libasound2-dev` and `pkg-config` to build. Without alsa-lib 1.2.13 or newer the
//! crate still builds, and [`Client::open`] returns [`Error::Unsupported`], naming the reason.
//! Windows MIDI Services needs Windows 11 25H2 (or the service installed) and, where the API is
//! not part of the system, `Windows.Devices.Midi2.dll` beside the executable (see the
//! `tutti-midi-services` crate's docs, "The API's DLL").
//!
//! # What a port carries
//!
//! A port is in one Protocol, MIDI 1.0 or MIDI 2.0, or in none yet agreed ([`Port::protocol`] is
//! `None`). A port in MIDI 1.0 takes every UMP message type but 0x4 (MIDI 2.0 Channel Voice), and
//! a port in MIDI 2.0 every type but 0x2 (MIDI 1.0 Channel Voice), as M2-104 sections 3.2, 3.2.1
//! and 3.3.1 say. A packet sent that the port does not take is refused with
//! [`Error::NotInProtocol`], and one received is counted in [`Input::losses`]. A port whose
//! protocol is `None` refuses nothing and drops nothing.
//!
//! WinMM and Web MIDI carry a MIDI 1.0 byte stream (M2-104 section 6.2). This crate packs its
//! bytes into UMP System (0x1), MIDI 1.0 Channel Voice (0x2) and System Exclusive 7-bit (0x3)
//! packets on Group 1, and back. A packet that has no bytes on a byte stream is refused with
//! [`Error::NoByteStreamForm`].
//!
//! This crate never translates between MIDI 1.0 and MIDI 2.0 messages. The rules for that
//! translation are in M2-104 Appendix D.
//!
//! # Threads
//!
//! Some systems need a thread: ALSA's poll loop, Core MIDI's run loop, WinMM's list and timed
//! sends. The client starts it, names it `tutti-midi-os`, and joins it in [`Client::close`] and
//! when the last of the client and its handles is dropped. The application starts none. (Core MIDI's
//! thread runs for the rest of the process and is never joined, because Apple says not to dispose
//! of the process's client.)
//!
//! # Time
//!
//! [`Arrival::arrived_at`], the `at` of [`Output::send_at`] and [`Client::now`] are a
//! [`tutti_ump::Instant`]: microseconds counted from the moment the [`Client`] was opened. A
//! client has one origin, so instants of two clients, or of a client and a
//! `tutti-network-midi-udp` link, cannot be compared.
//!
//! # Errors
//!
//! One [`Error`] serves the crate, and converts into an [`std::io::Error`]. A failure of the
//! whole client (the service stopped, access denied) is not an event: it is [`Client::error`],
//! [`Client::is_closed`] and a call of the [`Builder::notify`] function.
//!
//! # Types of the API
//!
//! The API's types come from two crates this one re-exports under their own names, so an
//! application names them through this crate and has the version the client was built with:
//! [`tutti_ump`] (`Ump`, `Instant`, `discovery::Endpoint`, and `tutti_ump::tutti_units::Losses`,
//! the type of the loss counts) and [`tutti_rt_main_thread`] (`MainThreadMarker`).
//!
//! # Features
//!
//! - `midi-services` (on by default) and `winmm`: the Windows backends, Windows MIDI Services and
//!   WinMM. Both may be on, and neither replaces the other: the application chooses at run time
//!   with [`Builder::backend`] among [`Backend::available`], and a backend whose feature is off
//!   is refused by name at [`Builder::open`] with [`Error::Unsupported`]. Nothing falls back to
//!   the other: where Windows MIDI Services is missing or stopped, [`Client::error`] is
//!   [`Error::Unavailable`] and the application may open WinMM. Both features have no effect off
//!   Windows.
//! - `serde`: `Serialize` and `Deserialize` on [`PortDirection`], [`OsPortIdentity`] and
//!   [`WinMmPort`].
//! - `sequencer-tests`, `services-tests` and `winmm-tests`: test suites that need the
//!   kernel's `snd-seq` or a running Windows MIDI service. Off by default.
//!
//! ALSA, Core MIDI and Web MIDI have no feature: the target selects them.
#![cfg_attr(docsrs, feature(doc_cfg))]
#![cfg_attr(
    all(target_arch = "wasm32", target_os = "unknown"),
    allow(
        clippy::arc_with_non_send_sync,
        reason = "a web backend's handles are not Send or Sync, and nothing on the web shares them across threads"
    )
)]
#![forbid(unsafe_code)]

#[cfg(not(target_has_atomic = "64"))]
compile_error!(
    "tutti-midi-os needs native 64-bit atomics: it counts what its MIDI threads lose. The \
     pure form of MIDI is tutti-midi-spec, whose messages and machines need no atomics."
);

// The README's examples are compiled as doctests, though its text is not part of these docs.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

mod backend;
#[cfg(any(services_backend, winmm_backend, target_os = "macos", test))]
mod batch;
mod builder;
mod capabilities;
mod client;
mod core;
pub mod custom;
mod endpoint;
mod endpoint_info;
mod error;
mod event;
mod identity;
mod input;
mod input_state;
mod midi1;
mod notify;
mod one_shot;
mod output;
mod output_state;
#[cfg(any(
    all(target_os = "linux", alsa_backend),
    services_backend,
    target_os = "macos",
    web_backend,
    test
))]
mod pairing;
mod port;
#[cfg(any(services_backend, winmm_backend, web_backend, test))]
mod port_ids;
mod port_table;
#[cfg(any(target_os = "macos", test))]
mod process_thread;
mod queue;
// What an output scheduled with a system that holds the packets and cannot be asked for them.
mod packet_filter;
#[cfg(any(services_backend, target_os = "macos", test))]
mod scheduled;
mod status;
#[cfg(test)]
mod test_support;
pub mod virtual_endpoint;

pub use backend::Backend;
pub use builder::Builder;
pub use capabilities::Capabilities;
pub use client::Client;
pub use endpoint::VirtualEndpoint;
pub use endpoint_info::EndpointInfo;
pub use error::{Error, Unavailable};
pub use event::{Arrival, Event};
pub use identity::{OsPortIdentity, WinMmPort};
pub use input::Input;
pub use output::Output;
pub use port::{Port, PortDirection, PortId};
pub use tutti_rt_main_thread;
pub use tutti_ump;
