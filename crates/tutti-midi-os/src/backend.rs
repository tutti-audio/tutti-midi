//! The operating system's backend, chosen by target. Every backend gives this module's items the
//! same names; nothing outside it branches on the platform.
//!
//! - Linux with alsa-lib 1.2.10 or newer: ALSA's UMP sequencer ([`alsa`]).
//! - Every other target: the `Unsupported` backend, which refuses [`open`] by name, so the one
//!   public surface compiles everywhere.

#[cfg(all(target_os = "linux", alsa_ump))]
mod alsa;
#[cfg(all(target_os = "linux", alsa_ump))]
pub(crate) use alsa::{Input, Output, Platform, open, open_input, open_output, publish, spawn};

#[cfg(not(all(target_os = "linux", alsa_ump)))]
mod unsupported;
#[cfg(not(all(target_os = "linux", alsa_ump)))]
pub(crate) use unsupported::{
    Input, Output, Platform, open, open_input, open_output, publish, spawn,
};
