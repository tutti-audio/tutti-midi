#![doc = include_str!("../README.md")]
//!
//! # Examples
//!
//! Connect a Client to a Host, send a note and close. Nothing is sent or received until the
//! [`LinkLoop`] runs, so it gets a thread of its own:
//!
//! ```no_run
//! use std::net::UdpSocket;
//! use std::num::{NonZeroU16, NonZeroU8, NonZeroUsize};
//! use std::time::Duration;
//! use tutti_network_midi::{
//!     Client, CommandTimeout, Credentials, EndpointIdentity, Event, EventCapacity,
//!     Fec, IdleInterval, IdleStop, LivenessTimeout, PendingTimeout, PingInterval, ReorderWait,
//!     RepeatInterval, RetransmitBuffer, RetransmitRequestLimit, SessionConfig,
//! };
//! use tutti_network_midi_udp::NetworkLink;
//! use tutti_ump::{Instant, Ump};
//! use tutti_ump::stream::{EndpointName, ProductInstanceId};
//!
//! // M2-124 gives few of the session figures, so the application chooses them.
//! let ms = Duration::from_millis;
//! let session = SessionConfig::new(
//!     PingInterval::new(ms(2_000)).unwrap(),
//!     LivenessTimeout::new(ms(6_000)).unwrap(),
//!     CommandTimeout::new(ms(5_000)).unwrap(),
//!     PendingTimeout::new(ms(60_000)).unwrap(),
//!     IdleStop::new(ms(2_000)).unwrap(),
//!     NonZeroU16::new(256).unwrap(),
//!     NonZeroUsize::new(8).unwrap(),
//! )
//! .fec(Some(Fec::new(NonZeroU8::new(2).unwrap())))
//! .retransmit(Some(RetransmitBuffer::new(NonZeroUsize::new(256).unwrap())))
//! .requests(Some(RetransmitRequestLimit::new(NonZeroU8::new(5).unwrap())))
//! .idle_interval(IdleInterval::new(ms(10)).unwrap())
//! .reorder_wait(ReorderWait::new(ms(10)).unwrap())
//! .repeat_interval(RepeatInterval::new(ms(500)).unwrap());
//! let identity = EndpointIdentity::new(
//!     EndpointName::new("Laptop").unwrap(),
//!     ProductInstanceId::new("LAPTOP-1").unwrap(),
//! )
//! .unwrap();
//! let host_address = "192.168.1.20:5673".parse().unwrap();
//! let events_kept = EventCapacity::new(NonZeroUsize::new(4096).unwrap());
//! let client = Client::new(
//!     identity,
//!     Credentials::none(),
//!     session,
//!     host_address,
//!     events_kept,
//!     Instant::from_micros(0),
//! );
//!
//! // Bind the socket the Host will see as the Client's address.
//! let socket = UdpSocket::bind("0.0.0.0:0")?;
//! let (link, link_loop) = NetworkLink::connect(socket, client);
//!
//! // The loop blocks while it runs: give it a thread. It waits for datagrams for at most 100 ms
//! // at a time, which is also how late it notices that the link was closed.
//! let runner = std::thread::spawn(move || link_loop.run(ms(100), ms(1)));
//!
//! // Start the Session, then read events until the Host's answer arrives.
//! link.with(|client, now| client.connect(now))?;
//! loop {
//!     match link.next_event() {
//!         Some(Event::Established { .. }) => break,
//!         Some(_) => {}
//!         None => std::thread::sleep(ms(5)),
//!     }
//! }
//!
//! // The Session is open: send MIDI.
//! let note_on = Ump::masked([0x4090_0000 | (60 << 8), 0x8000_0000, 0, 0]);
//! link.with(|client, now| client.send(now, &[note_on]))??;
//!
//! // Closing sends a Bye and makes the loop return `Ok`.
//! link.close();
//! runner.join().unwrap()?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! A Host is built the same way with [`NetworkLink::host`] and a
//! [`Host`](tutti_network_midi::Host); give it an [`OsNonceSource`].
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
mod role;
mod udp;

pub use nonce::OsNonceSource;
pub use role::Role;
pub use udp::{LinkLoop, NetworkLink};
