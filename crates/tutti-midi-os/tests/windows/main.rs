//! The Windows backends against the service that is on the machine, with another application for a
//! peer.
//!
//! The peer is a `tutti-midi-services` session or a `tutti-winmm` port used as those crates'
//! public API gives them, never a fake. Every endpoint a test uses is a loopback pair the service
//! makes with its `midi loopback create` tool, named for the process, so no other test or process
//! shares it: what this crate sends to one end arrives at the other, where the peer reads it.
//!
//! The suites need the service running, the `midi` tool on the PATH, and `Windows.Devices.Midi2.dll`
//! beside the test binary (`tutti-midi-services`' docs, "The API's DLL"); a missing one is a
//! failure with its name, never a skip. Run them with `--features services-tests` and
//! `--features winmm-tests`.
//!
//! A pair made or removed moves winmm's list, so one test runs at a time: `.config/nextest.toml`
//! gives the binary a group of one, and [`support::slot`] holds the same bound under `cargo test`.
//!
//! No test asserts a time: waits are for an event, with a generous bound that only guards a hang.
#![cfg(windows)]

mod support;

#[cfg(all(
    services_backend,
    winmm_backend,
    feature = "services-tests",
    feature = "winmm-tests"
))]
mod choice;

#[cfg(all(services_backend, feature = "services-tests"))]
mod services;
#[cfg(all(winmm_backend, feature = "winmm-tests"))]
mod winmm;
