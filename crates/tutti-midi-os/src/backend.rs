//! The operating system's backends, each an implementation of the traits of [`custom`](crate::custom).
//!
//! - Linux with alsa-lib 1.2.13 or newer at build time: ALSA's UMP sequencer (`alsa`).
//! - Windows: Windows MIDI Services (`midi_services`, the `midi-services` feature) and WinMM
//!   (`winmm`, the `winmm` feature), either or both, chosen at run time.
//!
//! [`backends`](crate::backends) opens the one that is chosen.

#[cfg(all(target_os = "linux", alsa_backend))]
pub(crate) mod alsa;
// Its pure parts (the times a service schedules, the ports winmm lists) are tested on every target.
#[cfg(any(services_backend, test))]
pub(crate) mod midi_services;
#[cfg(any(winmm_backend, test))]
pub(crate) mod winmm;
