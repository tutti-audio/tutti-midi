//! The operating system's backend, chosen by target. Every backend gives this module's items the
//! same names; nothing outside it branches on the platform.
//!
//! - Linux with alsa-lib 1.2.13 or newer at build time: ALSA's UMP sequencer (`alsa`).
//! - Windows: Windows MIDI Services (`midi_services`, the `midi-services` feature) and WinMM
//!   (`winmm`, the `winmm` feature), either or both, chosen at run time (`windows`).
//! - Every other target, and Linux built without that alsa-lib: the `Unsupported` backend, which
//!   refuses [`open`] by name, so the one public surface compiles everywhere.

#[cfg(all(target_os = "linux", alsa_backend))]
mod alsa;
#[cfg(all(target_os = "linux", alsa_backend))]
pub(crate) use alsa::{Input, Output, Platform, open, open_input, open_output, publish, spawn};

// The stand-in of a Windows backend whose feature is off.
#[cfg(all(windows, not(all(services_backend, winmm_backend))))]
mod absent;
// Its pure parts (the times a service schedules, the ports winmm lists) are tested on every target.
#[cfg(any(services_backend, test))]
mod midi_services;
#[cfg(windows)]
mod windows;
#[cfg(any(winmm_backend, test))]
mod winmm;
#[cfg(windows)]
pub(crate) use windows::{Input, Output, Platform, open, open_input, open_output, publish, spawn};

#[cfg(not(any(all(target_os = "linux", alsa_backend), windows)))]
mod unsupported;
#[cfg(not(any(all(target_os = "linux", alsa_backend), windows)))]
pub(crate) use unsupported::{
    Input, Output, Platform, open, open_input, open_output, publish, spawn,
};
