//! Builds and reads the UMP Endpoint descriptions that two MIDI 2.0 peers exchange, and names the
//! MPE mode of a session.
//!
//! See [`endpoint`] for the functions and [`MpeMode`] for the mode.

pub mod endpoint;
mod mpe_mode;

pub use mpe_mode::MpeMode;
