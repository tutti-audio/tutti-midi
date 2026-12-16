#![doc = include_str!("../README.md")]
//!
//! # Backends
//!
//! The operating system's own backends ([`Backend`]) and a backend of your own
//! ([`Builder::custom`]) are the same kind of thing: an implementation of the traits of the
//! [`custom`] module. A [`Client`] made on either behaves the same, and
//! [`Client::capabilities`] tells what its backend can do.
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
//! - `midi-services` (on by default) and `winmm`: the Windows backends, Windows MIDI Services and
//!   WinMM. Both may be on, and neither replaces the other: the application chooses at run time with
//!   [`Builder::backend`] among [`Backend::available`], and a backend whose feature is off is refused by
//!   name at [`Builder::open`]. There is no silent fallback: where Windows MIDI Services is missing
//!   or stopped, [`Client::error`] is [`Error::Unavailable`] and the application may open WinMM. They have no
//!   effect off Windows.
//! - `serde`: `Serialize` and `Deserialize` on [`PortDirection`], [`OsPortIdentity`] and
//!   [`WinMmPort`].
//! - `sequencer-tests`: the Linux suite that needs `snd-seq`. Off by default.
//!
//! ALSA, Core MIDI and Web MIDI have no feature: the target selects them. This release has the ALSA
//! backend, which needs alsa-lib 1.2.13 or newer when the crate is built (without it the crate
//! builds and [`Builder::open`] is [`Error::Unsupported`], naming the reason), the Core MIDI backend,
//! the two Windows backends and the Web MIDI backend (`wasm32-unknown-unknown`).
#![cfg_attr(docsrs, feature(doc_cfg))]
#![cfg_attr(
    all(target_arch = "wasm32", target_os = "unknown"),
    allow(
        clippy::arc_with_non_send_sync,
        reason = "a web backend's handles are not Send or Sync, and nothing on the web shares them across threads"
    )
)]
#![forbid(unsafe_code)]

mod backend;
mod backends;
#[cfg(any(services_backend, winmm_backend, target_os = "macos", test))]
mod batch;
mod builder;
mod capabilities;
mod client;
mod core;
pub mod custom;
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
mod port_table;
mod queue;
// What an output scheduled with a system that holds the packets and cannot be asked for them.
#[cfg(any(services_backend, target_os = "macos", test))]
mod scheduled;
pub mod virtual_endpoint;
mod warm;
// WinMM's: the one backend that holds the packets of `send_at` itself.
#[cfg(any(winmm_backend, test))]
mod schedule;
mod status;
#[cfg(test)]
mod test_support;
mod time;

pub use backends::Backend;
pub use builder::Builder;
pub use capabilities::Capabilities;
pub use client::Client;
pub use endpoint_info::{EndpointInfo, FunctionBlockInfo};
pub use error::{Error, Unavailable};
pub use event::{Arrival, Event};
pub use identity::{OsPortIdentity, WinMmPort};
pub use input::Input;
pub use output::Output;
pub use port::{Port, PortDirection, PortId};
pub use tutti_rt_main_thread;
pub use tutti_ump;
pub use virtual_endpoint::VirtualEndpoint;
