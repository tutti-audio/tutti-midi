#![doc = include_str!("../README.md")]
//! Network MIDI 2.0 (M2-124) over the operating system: the UDP socket loop, mDNS discovery and the
//! operating system's random bytes, which drive the sans-IO machines of `tutti-midi-network`.
//!
//! - [`NetworkLink`] runs a [`NetworkEndpoint`](tutti_midi_network::NetworkEndpoint) over a
//!   `std::net::UdpSocket`, fed by the [`LinkLoop`] the application runs on a thread it picks; its
//!   events are a `Stream`.
//! - [`Advertisement`] and [`Browser`] publish and find Hosts by mDNS.
//! - [`OsNonceSource`] is the [`NonceSource`](tutti_midi_network::NonceSource) of a
//!   [`Host`](tutti_midi_network::Host) that issues random nonces.

#![forbid(unsafe_code)]

mod defaults;
mod mdns;
mod nonce;
mod outbox;
mod udp;
mod wakers;

pub use defaults::{
    MAX_QUEUED_EVENTS, MAX_SESSIONS, auth_throttle, client, host_config, session_config,
};
pub use mdns::{Advertisement, Browser, FoundHost, HostEvent, MdnsError, PendingHosts};
pub use nonce::OsNonceSource;
pub use udp::{LinkError, LinkLoop, NetworkEvents, NetworkLink, PendingEvents};
