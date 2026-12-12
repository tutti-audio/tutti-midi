//! Helpers the tutti-midi crates' tests share: MIDI message builders and a bounded
//! `block_on`. It is a dev-dependency only and never ships.

mod block_on;
mod midi;

pub use block_on::block_on_within;
pub use midi::{device_identity_one_byte_manufacturer, ms, note_off, note_on};
