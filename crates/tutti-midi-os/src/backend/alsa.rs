//! The Linux backend: ALSA's UMP sequencer, through `tutti-alsa`.
//!
//! Built only where alsa-lib is 1.2.10 or newer (`cfg(alsa_ump)`, from `build.rs`).
//!
//! # Clients
//!
//! Each sequencer client is a UMP client with its own descriptors, so one device going quiet
//! stalls no other's reads:
//!
//! - the watch client, which the thread lists on and which is subscribed to the system announce
//!   port, so no change is missed;
//! - one client per [`Input`], handed to the thread, which polls its descriptors;
//! - one client per [`Output`], held under a lock by the output;
//! - one client per published Endpoint, shared by the thread (reads) and the sender (sends).
//!
//! A new client announces itself to every watcher, so listing never opens a client of its own,
//! and the listing skips every client this crate opened.
//!
//! # Thread
//!
//! One thread, named `tutti-midi-os`, polls the watch client's descriptors, every input's and
//! a wake socket, reads what is ready, and queues it. The wake socket is written when an input
//! or output opens, and at close.

mod client;
mod clock;
mod endpoint_info;
mod input;
mod output;
mod own;
mod poll;
mod ports;
mod publish;
mod watch;

pub(crate) use client::{Platform, open, spawn};
pub(crate) use input::{Input, open_input};
pub(crate) use output::{Output, open_output};
pub(crate) use publish::publish;

use tutti_alsa::Error as AlsaError;

use crate::{Error, PortHandle};

/// A failed call of alsa-lib as this crate's error: the call named, its code, and the binding's
/// error as the source.
fn os_error(error: AlsaError) -> Error {
    let call = match &error {
        AlsaError::Call { operation, .. } => operation.name(),
        _ => "ALSA",
    };
    let code = error.raw_os_error();
    Error::os(call, code, error)
}

/// `EBUSY`: another client holds what was asked for.
const EBUSY: i32 = 16;
/// `ENOENT` and `ENXIO`: the client or port is not there.
const GONE: [i32; 2] = [2, 6];

/// The error of a subscription alsa-lib refused: another client holds the port, or the port went
/// away between the listing and the call.
fn subscription_error(error: AlsaError, handle: PortHandle) -> Error {
    match error.raw_os_error() {
        Some(code) if code == -EBUSY => Error::ResourceBusy,
        Some(code) if GONE.iter().any(|gone| code == -gone) => Error::NotFound(handle),
        _ => os_error(error),
    }
}

#[cfg(test)]
mod tests;
