//! Bridging what the specifications leave open: the UMP Endpoint an application presents and how
//! a peer's declaration is read ([`endpoint`]), and how a session treats MPE ([`MpeMode`]).

pub mod endpoint;
mod mpe_mode;

pub use mpe_mode::MpeMode;
