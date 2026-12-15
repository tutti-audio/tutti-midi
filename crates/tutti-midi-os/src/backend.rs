//! The operating system's backend, chosen by target. Every backend gives this module's items the
//! same names; nothing outside it branches on the platform.
//!
//! - Linux with alsa-lib 1.2.13 or newer at build time: ALSA's UMP sequencer (`alsa`).
//! - Every other target, and Linux built without that alsa-lib: the `Unsupported` backend, which refuses [`open`] by name, so the one
//!   public surface compiles everywhere.

#[cfg(all(target_os = "linux", alsa_backend))]
mod alsa;
#[cfg(all(target_os = "linux", alsa_backend))]
pub(crate) use alsa::{Input, Output, Platform, open, open_input, open_output, publish, spawn};

#[cfg(not(all(target_os = "linux", alsa_backend)))]
mod unsupported;
#[cfg(not(all(target_os = "linux", alsa_backend)))]
pub(crate) use unsupported::{
    Input, Output, Platform, open, open_input, open_output, publish, spawn,
};
