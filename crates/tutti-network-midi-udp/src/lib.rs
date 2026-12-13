#![doc = include_str!("../README.md")]
//! Network MIDI 2.0 (M2-124) over the operating system: the UDP socket loop, mDNS discovery and the
//! operating system's random bytes, which drive the sans-IO machines of `tutti-network-midi`.
//!
//! - [`NetworkLink`] runs a [`Role`] over a
//!   `std::net::UdpSocket`, fed by the [`LinkLoop`] the application runs on a thread it picks; its one
//!   [`NetworkEvents`], returned beside the link and its loop, is a `Stream`.
//! - [`mdns::Advertisement`] and [`mdns::Browser`] publish and find Hosts by mDNS (M2-124 section 4).
//! - [`OsNonceSource`] is the [`NonceSource`](tutti_network_midi::NonceSource) of a
//!   [`Host`](tutti_network_midi::Host) that issues random nonces.
//!
//! # Time
//!
//! The machines take a [`tutti_ump::Instant`]: microseconds since an origin. This crate reads the
//! operating system's clock and is where it becomes one. One link, one origin: a [`NetworkLink`]
//! takes its origin when it is made, and every instant it hands out (the `now` of
//! [`NetworkLink::with`], [`NetworkLink::now`]) and every deadline it waits on is counted from
//! it. Instants of two links do not compare.

#![forbid(unsafe_code)]

pub mod mdns;
mod nonce;
mod outbox;
mod role;
mod udp;

pub use nonce::OsNonceSource;
pub use role::Role;
pub use udp::{LinkError, LinkLoop, NetworkEvents, NetworkLink, PendingEvents};
