//! Play MIDI from one device to another over a network.
//!
//! This crate speaks *Network MIDI 2.0* (the standard M2-124), which carries MIDI messages over
//! UDP. One device is the *Host* and waits to be joined. The other is the *Client* and invites
//! itself. Once the Host accepts, the two have a *Session* and either may send.
//!
//! With this crate you can join a Host, be a Host, and find the Hosts on your local network.
//!
//! # Quick start
//!
//! Join another device on the network and play middle C on it. The device you join is the *Host*,
//! and your program is the *Client*. Put your Host's address in place of the one here:
//!
//! ```no_run
//! use std::sync::mpsc;
//! use tutti_network_midi_udp::Builder;
//! use tutti_network_midi_udp::tutti_network_midi::{EndpointIdentity, Event};
//! use tutti_network_midi_udp::tutti_ump::Ump;
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     // The link calls this function when an event may be waiting.
//!     let (wake, woken) = mpsc::sync_channel(1);
//!     // Your name, and an identifier of this device, as the Host sees them.
//!     let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
//!     let link = Builder::new()
//!         .notify(move || {
//!             let _ = wake.try_send(());
//!         })
//!         .connect("192.168.1.20:5673", identity)?;
//!
//!     // Wait for the Host to accept.
//!     loop {
//!         match link.next_event().map(|arrival| arrival.event) {
//!             Some(Event::Established { .. }) => break,
//!             Some(Event::Closed { reason, .. }) => {
//!                 return Err(format!("the Host said no: {reason:?}").into());
//!             }
//!             Some(_) => {}
//!             None => {
//!                 if let Some(error) = link.error() {
//!                     return Err(error.into());
//!                 }
//!                 woken.recv()?;
//!             }
//!         }
//!     }
//!
//!     // Note On, then Note Off, for middle C (MIDI 1.0 messages in MIDI 2.0 packets).
//!     link.send(&[Ump::masked([0x2090_3C64, 0, 0, 0])])?;
//!     link.send(&[Ump::masked([0x2080_3C00, 0, 0, 0])])?;
//!     // Says goodbye to the Host and stops the link's thread.
//!     link.close();
//!     Ok(())
//! }
//! ```
//!
//! # Being the Host
//!
//! Accept whoever invites you, and print the notes they send:
//!
//! ```no_run
//! use std::sync::mpsc;
//! use tutti_network_midi_udp::Builder;
//! use tutti_network_midi_udp::tutti_network_midi::{EndpointIdentity, Event};
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let (wake, woken) = mpsc::sync_channel(1);
//!     let identity = EndpointIdentity::new("Studio", "HOST-1")?;
//!     // Port 5673 on every network interface.
//!     let host = Builder::new()
//!         .notify(move || {
//!             let _ = wake.try_send(());
//!         })
//!         .host("0.0.0.0:5673", identity)?;
//!
//!     loop {
//!         while let Some(arrival) = host.next_event() {
//!             match arrival.event {
//!                 Event::Invitation { peer, .. } => host.accept(peer)?,
//!                 Event::Ump { peer, packet } => println!("{peer}: {:08x?}", packet.words()),
//!                 _ => {}
//!             }
//!         }
//!         if let Some(error) = host.error() {
//!             return Err(error.into());
//!         }
//!         woken.recv()?;
//!     }
//! }
//! ```
//!
//! To admit Clients without asking, or only those that know a password, see
//! [`Builder::admit_all`], [`Builder::shared_secret`] and [`Builder::users`].
//!
//! # Choosing a password
//!
//! - **Keep a saved one in the system's password store**, not in a project file, which gets
//!   copied and shared.
//! - **Make it long and random.** A secret of 4 or 6 digits is found at once by someone who
//!   recorded the traffic of one login.
//! - **Over the internet, put the connection behind a VPN.**
//!
//! A login does not hide or protect the MIDI itself. The protocol crate says in full
//! [what a login protects against](tutti_network_midi#what-a-login-protects-against).
//!
//! # Which type do you need?
//!
//! **To join or to be a Host**, use [`NetworkLink`]: its [`connect`](NetworkLink::connect) makes a
//! Client and its [`host`](NetworkLink::host) a Host.
//!
//! **To change a setting**, such as repeating data on a network that loses packets, use a
//! [`Builder`].
//!
//! **To find Hosts** instead of typing an address, use an [`mdns::Browser`].
//!
//! **To be found**, keep an [`mdns::Advertisement`] while your Host runs.
//!
//! # Sending on time
//!
//! Every time is an [`Instant`](tutti_ump::Instant), a count of microseconds from when the link was
//! made. [`NetworkLink::now`] reads it, [`NetworkLink::send_at`] sends at it, and each received
//! event has one in [`Arrival::queued_at`]. Instants of two links cannot be compared.
//!
//! # Errors
//!
//! Every call that can fail returns [`Error`]. A failure that ends a link later is read with
//! [`NetworkLink::error`].
//!
//! # Threads
//!
//! A [`NetworkLink`] starts one thread, named `tutti-network-midi-udp`. An [`mdns::Browser`] starts
//! one, named `tutti-network-midi-udp-mdns`. Closing or dropping the value stops and joins it
//! (a browser gives up on an mDNS service that does not stop in time).
//!
//! A panic on a thread is caught and reported by `error()` as [`Error::Panicked`]; it does not
//! reach your program. [`NetworkLink`], [`mdns::Browser`], [`mdns::Advertisement`], [`Builder`] and
//! [`Error`] are `Send` and `Sync`.
//!
//! # Platform support
//!
//! The crate needs `std`, a network and native 64-bit atomics. It does not build for
//! `wasm32-unknown-unknown`, where its socket and mDNS dependencies have nothing to stand on.
//!
//! # Types from other crates
//!
//! Four crates whose types appear here are re-exported. Name them through this crate and you have
//! the version it was built with:
//!
//! - [`tutti_network_midi`]: the protocol itself (`Event`, `EndpointIdentity`, `Client`, `Host`).
//! - [`tutti_ump`]: MIDI 2.0 packets (`Ump`, `Instant`).
//! - [`tutti_units`]: `Losses`, the type of the loss counts.
//! - [`mdns_sd`]: the error inside [`Error::Mdns`], and the service that [`mdns::FoundHost`] reads.
//!
//! ```no_run
//! use tutti_network_midi_udp::{NetworkLink, tutti_network_midi, tutti_ump, tutti_units};
//!
//! # fn demo(link: NetworkLink<tutti_network_midi::Host>) {
//! let _: tutti_ump::Instant = link.now();
//! let _: tutti_units::Losses = link.losses();
//! let _: Option<tutti_network_midi::Event> = link.next_event().map(|arrival| arrival.event);
//! # }
//! ```
#![forbid(unsafe_code)]

#[cfg(not(target_has_atomic = "64"))]
compile_error!(
    "tutti-network-midi-udp needs native 64-bit atomics: its link thread and its caller \
     share counts. The pure form of MIDI is tutti-midi-spec, whose messages and machines \
     need no atomics."
);

mod error;
mod link;
pub mod mdns;
mod nonce;
mod role;
mod thread;

pub use error::Error;
pub use link::{Arrival, Builder, NetworkLink};
pub use mdns_sd;
pub use nonce::OsNonceSource;
pub use role::Role;
pub use tutti_network_midi;
pub use tutti_ump;
pub use tutti_units;

// The README's examples are compiled as tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
