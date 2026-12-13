#![doc = include_str!("../README.md")]
//!
//! # Examples
//!
//! Connect a Client to a Host, send a note and close. Nothing is sent or received until the
//! [`LinkLoop`] runs, so it gets a thread of its own:
//!
//! ```no_run
//! use std::time::Duration;
//! use tutti_network_midi::{EndpointIdentity, Event};
//! use tutti_network_midi_udp::NetworkLink;
//! use tutti_ump::Ump;
//!
//! let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
//! let (link, link_loop) = NetworkLink::connect("192.168.1.20:5673", identity)?;
//! let runner = std::thread::spawn(move || link_loop.run());
//!
//! // Read events until the Host's answer arrives.
//! loop {
//!     match link.next_event() {
//!         Some(Event::Established { .. }) => break,
//!         Some(_) => {}
//!         None => std::thread::sleep(Duration::from_millis(5)),
//!     }
//! }
//!
//! // The Session is open: send MIDI.
//! let note_on = Ump::masked([0x4090_0000 | (60 << 8), 0x8000_0000, 0, 0]);
//! link.send(&[note_on])?;
//!
//! // Closing sends a Bye, repeats it until the Host answers, and then `run` returns `Ok`.
//! link.close();
//! runner.join().unwrap()?;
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
//! let (link, link_loop) = Builder::new()
//!     .fec(Some(2))
//!     .socket(UdpSocket::bind("0.0.0.0:0")?)
//!     .connect("192.168.1.20:5673", identity)?;
//! # drop((link, link_loop));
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
//! let (host, host_loop) = Builder::new()
//!     .users([("ada", "lovelace"), ("grace", "hopper")])
//!     .host("0.0.0.0:5673", EndpointIdentity::new("Studio", "HOST-1")?)?;
//! let (client, client_loop) = Builder::new()
//!     .user("ada", "lovelace")
//!     .connect("192.168.1.20:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
//! # drop((host, host_loop, client, client_loop));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Time
//!
//! The machines take a [`tutti_ump::Instant`]: microseconds since an origin. This crate reads the
//! operating system's clock and is where it becomes one. One link, one origin: a [`NetworkLink`]
//! takes its origin when it is made, and every instant it hands out (the `now` of
//! [`NetworkLink::with`], [`NetworkLink::now`]) and every deadline it waits on is counted from
//! it. Instants of two links do not compare.

#![forbid(unsafe_code)]

mod error;
pub mod mdns;
mod nonce;
mod role;
mod udp;

pub use error::Error;
pub use nonce::OsNonceSource;
pub use role::Role;
pub use udp::{Builder, LinkLoop, NetworkLink};
