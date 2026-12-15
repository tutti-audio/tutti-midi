#![doc = include_str!("../README.md")]
//!
//! # Examples
//!
//! List the ports the system offers, open the first input and read what arrives. The crate starts
//! one thread of its own where the system needs one to wait, and owns it: the application starts
//! nothing, and [`Client::next_event`] and [`Input::next_event`] never wait. [`Builder::notify`]
//! sets a hook the thread calls when something may be waiting, here to wake the thread that reads:
//!
//! ```no_run
//! use std::sync::mpsc;
//! use tutti_midi_os::{Builder, Event};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let (wake, woken) = mpsc::sync_channel(1);
//! let client = Builder::new()
//!     // Called on the crate's thread: it must not block, so it only signals.
//!     .notify(move || {
//!         let _ = wake.try_send(());
//!     })
//!     .open()?;
//!
//! // The first listing is complete at `Ready`.
//! 'listed: loop {
//!     woken.recv()?;
//!     while let Some(event) = client.next_event() {
//!         if matches!(event, Event::Ready) {
//!             break 'listed;
//!         }
//!     }
//! }
//! for port in client.ports() {
//!     println!("{} ({:?}, {})", port.name, port.direction, port.protocol);
//! }
//!
//! let port = client.ports().into_iter().find(|port| port.direction.is_input());
//! if let Some(port) = port {
//!     let input = client.open_input(&port)?;
//!     while let Some(arrival) = input.next_event() {
//!         println!("{:08x?} at {} us", arrival.ump.words(), arrival.at.as_micros());
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # Types of the API
//!
//! The API's types come from two crates this one re-exports under their own names, so an
//! application names them through this crate and has the version the client was built with:
//! [`tutti_ump`] (`Ump`, `Instant`, `discovery::Endpoint`, and `tutti_ump::tutti_units::Losses`,
//! the type of the loss counts) and [`tutti_rt_main_thread`] (`MainThreadMarker`).
//!
//! # Time
//!
//! [`Arrival::at`], the `at` of [`Output::send_at`] and [`Client::now`] are a [`tutti_ump::Instant`]:
//! microseconds since an origin. This crate reads the operating system's clock and is where it
//! becomes one. One client, one origin: a [`Client`] takes its origin when it is opened, and every
//! instant it hands out is counted from it. Instants of two clients, or of a client and a
//! `tutti-network-midi-udp` link, do not compare.
//!
//! # Errors
//!
//! One [`Error`] serves the crate, and converts into an [`std::io::Error`]. A failure of the
//! whole client (the service stopped, access denied) is not an event: it is [`Client::error`],
//! [`Client::is_closed`] and a call of the [`Builder::notify`] hook.
//!
//! # Features
//!
//! - `midi-services` and `winmm`: the Windows backends. Both may be on; the application chooses at
//!   run time with `windows::BuilderExt::api`, and a backend whose feature is off is refused by
//!   name at [`Builder::open`]. No effect in this release: the Windows backends follow, and
//!   [`Builder::open`] is [`Error::Unsupported`] there.
//! - `serde`: `Serialize` and `Deserialize` on [`PortDirection`], [`OsPortIdentity`] and
//!   [`WinMmPort`].
//! - `sequencer-tests`: the Linux suite that needs `snd-seq`. Off by default.
//!
//! ALSA, Core MIDI and Web MIDI have no feature: the target selects them. This release has the
//! ALSA backend, which needs alsa-lib 1.2.13 or newer when the crate is built; without it the
//! crate builds and [`Builder::open`] is [`Error::Unsupported`], naming the reason. Core MIDI, the
//! Windows backends and Web MIDI follow.
#![cfg_attr(docsrs, feature(doc_cfg))]
#![cfg_attr(
    not(all(target_os = "linux", alsa_backend)),
    allow(
        dead_code,
        reason = "no backend but ALSA's opens a client yet, so what a client does is not reached; this allow goes as the backends arrive"
    )
)]
#![forbid(unsafe_code)]

mod backend;
mod builder;
mod client;
mod core;
mod endpoint_info;
mod error;
mod event;
mod identity;
mod input;
mod input_state;
mod midi1;
mod output;
mod output_state;
mod pairing;
mod port;
mod port_table;
mod queue;
mod virtual_endpoint;
// Built under test until WinMM, the backend that holds timed sends, arrives.
#[cfg(test)]
mod schedule;
mod status;
mod time;
#[cfg(windows)]
pub mod windows;

pub use builder::Builder;
pub use client::Client;
pub use endpoint_info::{EndpointInfo, FunctionBlockInfo};
pub use error::{Error, Unavailable};
pub use event::{Arrival, Event};
pub use identity::{OsPortIdentity, WinMmPort};
pub use input::Input;
pub use output::Output;
pub use port::{Port, PortDirection, PortHandle};
pub use tutti_rt_main_thread;
pub use tutti_ump;
pub use virtual_endpoint::VirtualEndpoint;
