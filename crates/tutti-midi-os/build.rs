//! Turns the probe of `tutti-alsa` into this crate's cfg.
//!
//! `tutti-alsa` is an empty crate unless alsa-lib is 1.2.10 or newer, and it records a UMP Endpoint
//! of its own only from 1.2.13. It passes both probes to the crates that depend on it as
//! `DEP_ASOUND_ALSA_UMP` and `DEP_ASOUND_ALSA_UMP_CREATE`. This crate's ALSA backend, which
//! publishes Endpoints, is built under `cfg(alsa_backend)`, set when alsa-lib is 1.2.13 or newer;
//! without it the target has the `Unsupported` backend, as every other target has.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(alsa_backend)");
    // Cargo exports the dependency's `cargo:KEY=` lines as `DEP_ASOUND_KEY`, on Linux only, where
    // it is a dependency.
    if std::env::var_os("DEP_ASOUND_ALSA_UMP").is_some()
        && std::env::var_os("DEP_ASOUND_ALSA_UMP_CREATE").is_some()
    {
        println!("cargo:rustc-cfg=alsa_backend");
    }
}
