//! The Linux backend: ALSA's UMP sequencer, through `tutti-alsa`, as an implementation of
//! [`ClientInterface`](crate::custom::ClientInterface) and its handles.
//!
//! Built only where alsa-lib is 1.2.13 or newer (`cfg(alsa_backend)`, from `build.rs`).
//!
//! # Clients
//!
//! Each sequencer client is a UMP client with its own descriptors, so one device going quiet
//! stalls no other's reads:
//!
//! - the announce client, which the thread lists on and which is subscribed to the system announce
//!   port, so no change is missed;
//! - one client per input, handed to the thread, which polls its descriptors;
//! - one client per output, kept under a lock by the output;
//! - one client per published Endpoint, shared by the thread (reads) and the sender (sends).
//!
//! A new client announces itself to every client subscribed to the announce port, so listing never opens a client of its own,
//! and the listing skips every client this crate opened.
//!
//! # Thread
//!
//! One thread, named `tutti-midi-os`, polls the announce client's descriptors, every input's and
//! a wake socket, reads what is ready, and queues it. The wake socket is written when an input
//! or output opens, and at close.

mod announce;
mod client;
mod clock;
mod endpoint_info;
mod error;
mod input;
mod listing;
mod output;
mod own;
mod poll;
mod read_failures;
mod seq_client;
mod thread;
mod virtual_endpoint;

pub(crate) use client::open;
