#![doc = include_str!("../README.md")]
//! Network MIDI 2.0 over UDP (M2-124).
//!
//! The crate has two layers, each usable without the one above it. The socket loop and mDNS that
//! run them are `tutti-midi-network-udp`'s.
//!
//! - The wire format: [`Command`] is one Command Packet as a value, written by
//!   [`Command::write`] and read by [`Command::parse`]; [`parse`] reads a UDP
//!   payload's signature and yields its commands, [`DatagramBuilder`] writes one.
//!   Every refusal is a named [`ParseError`] or [`SignatureError`].
//! - The session machines: [`Client`] and [`Host`] hold the session states of
//!   section 6, authentication, keep-alive Pings, Session Reset, forward error
//!   correction, retransmit and the idle declaration. They take datagrams and
//!   an [`Instant`](web_time::Instant), and hand back [`Transmit`]s and
//!   [`Event`]s ([`NetworkEndpoint`]); they own no socket and read no clock.
//!   A [`Host`] takes its nonces from a [`NonceSource`], so the crate reads no random bytes.
//!
//! ```
//! use std::net::SocketAddr;
//! use web_time::Instant;
//! use tutti_ump::stream::{EndpointName, ProductInstanceId};
//! use tutti_midi_network::{
//!     Client, Credentials, EndpointIdentity, Event, Host, HostConfig, NetworkEndpoint, Nonce,
//!     NonceUnavailable, SessionConfig, SessionState,
//! };
//!
//! // An application passes a source of random bytes; this one issues a fixed nonce.
//! fn nonce() -> Result<Nonce, NonceUnavailable> {
//!     Ok(Nonce::new(*b"0123456789abcdef").unwrap())
//! }
//!
//! let identity = |name: &str, id: &str| {
//!     EndpointIdentity::new(EndpointName::new(name).unwrap(), ProductInstanceId::new(id).unwrap())
//!         .unwrap()
//! };
//! let (host_addr, client_addr): (SocketAddr, SocketAddr) =
//!     ("127.0.0.1:5673".parse().unwrap(), "127.0.0.1:50000".parse().unwrap());
//! let now = Instant::now();
//!
//! let mut host = Host::new(
//!     HostConfig::new(identity("Studio", "HOST-1")),
//!     nonce as fn() -> Result<Nonce, NonceUnavailable>,
//! );
//! let mut client = Client::new(
//!     identity("Laptop", "CLIENT-1"),
//!     Credentials::none(),
//!     SessionConfig::default(),
//!     host_addr,
//!     now,
//! );
//! client.connect(now);
//! // The invitation travels to the host, the acceptance back.
//! while let Some(sent) = client.poll_transmit() {
//!     host.on_message(client_addr, &sent.payload, now);
//! }
//! while let Some(sent) = host.poll_transmit() {
//!     client.on_message(host_addr, &sent.payload, now);
//! }
//! assert_eq!(client.state(), SessionState::Established);
//! assert!(matches!(client.poll_event(), Some(Event::Established { .. })));
//! ```
//!
//! # Not here
//!
//! A Session carries UMPs and nothing else; the UMP Stream conversation of Endpoint and Function Block
//! discovery is the application's, over [`Event::Ump`] and [`Client::send`].

#![forbid(unsafe_code)]

mod auth;
mod challenge;
mod command;
mod config;
mod datagram;
mod discovery;
mod endpoint;
mod event;
mod link;
mod policy;
mod sequence;
mod session;
mod text;

pub use auth::{Digest, Nonce, NonceSource, NonceUnavailable};
pub use command::{
    AuthChallenge, AuthMethods, AuthState, Bye, ByeReason, Command, EndpointIdentity, Header,
    Invitation, MAX_UMP_DATA_WORDS, Nak, NakReason, ParseError, PingId, RetransmitErrorReason,
    RetransmitRefusal, RetransmitRequest, UmpData, UmpDataError, UserAuthChallenge, UserAuthState,
    UserAuthentication,
};
pub use config::{Fec, IdleInterval, Requests, Retransmit, SessionConfig, Timer};
pub use datagram::{
    Commands, DatagramBuilder, MAX_DATAGRAM_BYTES, Refused, SIGNATURE, SignatureError, parse,
};
pub use discovery::{
    DiscoveryError, InstanceName, InstanceNameError, KEY_ENDPOINT_NAME, KEY_PRODUCT_INSTANCE_ID,
    SERVICE_TYPE, identity_from_txt, instance_name, txt_properties,
};
pub use endpoint::{Client, Host, HostConfig, MAX_QUEUED_EVENTS, NetworkEndpoint};
pub use event::{AuthFailure, EndedBy, Event, SendError, SessionState, Transmit};
pub use policy::{Admission, Credentials};
pub use sequence::SequenceNumber;
pub use text::{ByeText, NakText, Username};
