//! The Windows MIDI Services backend, through `tutti-midi-services`: UMP end to end, with the
//! service's own timestamps. Built on Windows with the `midi-services` feature.
//!
//! # Threads
//!
//! This backend starts no thread. The API calls back on threads of its own: the endpoint watcher's
//! change handler fills the client's list and events, and each connection's message handler fills
//! its input's queue. Each handler runs one call at a time, and calls the
//! [`notify`](crate::Builder::notify) hook after it queued something, with no lock of this crate
//! held.
//!
//! # Session
//!
//! One session, made when the client opens, belongs to the client; every connection of its inputs
//! and outputs is made from it. Closing the client stops the watcher; the session closes when the
//! last of the client, its handles and their handlers lets go of it.
//!
//! # Time
//!
//! The service stamps what it receives and takes a time for what it sends, in ticks of its clock
//! (`QueryPerformanceCounter`). A pairing of that clock with the client's, read between two
//! readings of the client's (`Pairing`), turns a stamp into an [`Arrival`](crate::Arrival) and a
//! `send_at` time into ticks.

#[cfg(services_backend)]
mod client;
#[cfg(services_backend)]
mod clock;
#[cfg(services_backend)]
mod endpoint_info;
#[cfg(services_backend)]
mod error;
#[cfg(services_backend)]
mod input;
#[cfg(services_backend)]
mod listing;
#[cfg(services_backend)]
mod output;
mod scheduled;
mod start;

#[cfg(services_backend)]
pub(crate) use client::{Platform, ThreadState, open, spawn};
#[cfg(services_backend)]
pub(crate) use input::{Input, open_input};
#[cfg(services_backend)]
pub(crate) use output::{Output, open_output};
