#![doc = include_str!("../README.md")]
//!
//! # Examples
//!
//! Connect a Client to a Host, send a note and close. A Client is made with
//! [`NetworkLink::connect`] (or [`Builder::connect`]). The link starts one thread of its own that
//! reads the socket and runs the Session timers; the application starts nothing and polls
//! [`next_event`](NetworkLink::next_event), which never waits and returns an [`Arrival`]: the
//! event and the time it arrived. [`Builder::notify`] sets a hook the thread calls when an event
//! may be waiting, here to wake the thread that reads events. [`Event::Established`](tutti_network_midi::Event::Established) says the
//! Host accepted the Invitation:
//!
//! ```no_run
//! use std::sync::mpsc;
//! use tutti_network_midi::{EndpointIdentity, Event};
//! use tutti_network_midi_udp::Builder;
//! use tutti_ump::Ump;
//!
//! let (wake, woken) = mpsc::sync_channel(1);
//! let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
//! let link = Builder::new()
//!     // Called on the link's thread: it must not block, so it only signals.
//!     .notify(move || {
//!         let _ = wake.try_send(());
//!     })
//!     .connect("192.168.1.20:5673", identity)?;
//!
//! // Read events until the Host's answer arrives.
//! 'established: loop {
//!     woken.recv()?;
//!     while let Some(arrival) = link.next_event() {
//!         if matches!(arrival.event, Event::Established { .. }) {
//!             break 'established;
//!         }
//!     }
//! }
//!
//! // The Session is open: send MIDI now, or at a time of the link's clock.
//! let note_on = Ump::masked([0x4090_0000 | (60 << 8), 0x8000_0000, 0, 0]);
//! link.send(&[note_on])?;
//! link.send_at(link.now() + std::time::Duration::from_millis(20), &[note_on])?;
//!
//! // Closing sends a Bye, repeats it until the Host answers (or the repeat timeout passes), stops
//! // the link's thread and joins it. Dropping the link sends the Bye once and does not wait.
//! link.close();
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! A [`Builder`] chooses the figures that must be known before the link exists, such as forward
//! error correction on a network that loses UDP packets. This Client repeats each UMP Data Command
//! twice and uses a socket the application bound:
//!
//! ```no_run
//! use std::net::UdpSocket;
//! use tutti_network_midi::EndpointIdentity;
//! use tutti_network_midi_udp::Builder;
//!
//! let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
//! let link = Builder::new()
//!     .fec(Some(2))
//!     .socket(UdpSocket::bind("0.0.0.0:0")?)
//!     .connect("192.168.1.20:5673", identity)?;
//! # drop(link);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! A Host is made with [`NetworkLink::host`]. It reports each Invitation as an
//! [`Event::Invitation`](tutti_network_midi::Event::Invitation), which the application answers with
//! [`accept`](NetworkLink::accept) or [`reject`](NetworkLink::reject). A [`Builder`] can instead
//! make it admit every Client ([`admit_all`](Builder::admit_all)), or those that know a shared
//! secret or have a user ([`shared_secret`](Builder::shared_secret), [`users`](Builder::users)); the
//! Client gives the same with [`secret`](Builder::secret) and [`user`](Builder::user), all as
//! plain strings:
//!
//! ```no_run
//! use tutti_network_midi::EndpointIdentity;
//! use tutti_network_midi_udp::Builder;
//!
//! let host = Builder::new()
//!     .users([("ada", "lovelace"), ("grace", "hopper")])
//!     .host("0.0.0.0:5673", EndpointIdentity::new("Studio", "HOST-1")?)?;
//! let client = Builder::new()
//!     .user("ada", "lovelace")
//!     .connect("192.168.1.20:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
//! # drop((host, client));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Errors
//!
//! Every fallible call returns [`Error`], one type for the crate: a refused setting
//! ([`Error::InvalidInput`], whose message is `setting: rule`), a socket that failed
//! ([`Error::Socket`]), an endpoint with no Session to send through ([`Error::Endpoint`]), a closed
//! link ([`Error::Closed`]), a thread that could not start or panicked ([`Error::Thread`],
//! [`Error::Panicked`]) and the causes of mDNS discovery. It is [`Clone`] and converts into
//! [`std::io::Error`]. A link whose thread ends records the error for [`NetworkLink::error`].
//!
//! A failure that ends a link is read with [`NetworkLink::error`]; print it with its causes by
//! following [`source`](std::error::Error::source):
//!
//! ```no_run
//! use std::error::Error as _;
//! # fn demo(link: tutti_network_midi_udp::NetworkLink<tutti_network_midi::Client>) {
//! if let Some(error) = link.error() {
//!     eprintln!("the link ended: {error}");
//!     let mut cause = error.source();
//!     while let Some(e) = cause {
//!         eprintln!("  caused by: {e}");
//!         cause = e.source();
//!     }
//! }
//! # }
//! ```
//!
//! # Threads
//!
//! A [`NetworkLink`] starts one thread of its own and a [`mdns::Browser`] another; both are
//! named after the crate, joined by `close` or `Drop`, and run a panic as [`Error::Panicked`]
//! rather than dying silently. [`NetworkLink`], [`mdns::Browser`], [`mdns::Advertisement`],
//! [`Builder`] and [`Error`] are `Send` and `Sync`.
//!
//! # Types of the API
//!
//! The API's types come from three crates this one re-exports under their own names, so an
//! application names them through this crate and has the version the link was built with:
//! [`tutti_network_midi`] (`Event`, `EndpointIdentity`, `Client`, `Host`), [`tutti_ump`] (`Ump`,
//! `Instant`, and `tutti_ump::tutti_units::Losses`, the type of the loss counts) and [`mdns_sd`]
//! (the cause inside [`Error::Mdns`], and the `ResolvedService` that
//! [`mdns::FoundHost::from_service`] takes). The re-exports are the dependencies' own types:
//!
//! ```no_run
//! use tutti_network_midi_udp::{tutti_network_midi, tutti_ump, NetworkLink};
//!
//! # fn demo(link: NetworkLink<tutti_network_midi::Host>) {
//! let _: tutti_ump::Instant = link.now();
//! let _: tutti_ump::tutti_units::Losses = link.losses();
//! let _: Option<tutti_network_midi::Event> = link.next_event().map(|arrival| arrival.event);
//! # }
//! ```
//!
//! # Time
//!
//! The machines take a [`tutti_ump::Instant`]: microseconds since an origin. This crate reads the
//! operating system's clock and is where it becomes one. One link, one origin: a [`NetworkLink`]
//! takes its origin when it is made, and every instant it hands out ([`NetworkLink::now`],
//! [`Arrival::at`]) and every deadline it waits on is counted from it. Instants of two links do not compare.

#![forbid(unsafe_code)]

mod error;
pub mod mdns;
mod nonce;
mod queue;
mod role;
mod udp;

pub use error::Error;
pub use mdns_sd;
pub use nonce::OsNonceSource;
pub use role::Role;
pub use tutti_network_midi;
pub use tutti_ump;
pub use udp::{Arrival, Builder, NetworkLink};
