//! The Linux backend against the kernel's sequencer, with another application for a peer.
//!
//! The peer is a `tutti_alsa::Client` used as `tutti-alsa`'s public API gives it, never a fake:
//! what this crate sends is read by a client of the sequencer, and what the peer sends is what
//! this crate reads. The suite needs `snd-seq` loaded and `/dev/snd/seq` open to the user, and
//! kernel 6.5 or newer for UMP clients (`snd-ump`): run it with `--features sequencer-tests`.
//!
//! The sequencer has 64 dynamic client slots and each test here opens a few, so run at most four
//! tests at a time (`cargo test -- --test-threads=4`; `.config/nextest.toml` sets the same for
//! `cargo nextest`). Every client a test opens has a name no other test or process shares.
//!
//! No test asserts a time: waits are for an event, with a generous bound that only guards a hang.
#![cfg(all(target_os = "linux", alsa_backend, feature = "sequencer-tests"))]

mod legacy;
mod lifecycle;
mod list;
mod publish;
mod receive;
mod send;
mod support;
