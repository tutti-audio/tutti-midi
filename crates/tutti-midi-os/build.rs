//! Turns the probe of `tutti-alsa` into this crate's cfgs.
//!
//! `tutti-alsa` is empty unless alsa-lib is 1.2.10 or newer, and it passes the probe to the crates
//! that depend on it as `DEP_ASOUND_ALSA_UMP`. This crate's ALSA backend is built under
//! `cfg(alsa_ump)` and publishing a UMP Endpoint under `cfg(alsa_ump_create)` (alsa-lib 1.2.13 or
//! newer); without them the target has the `Unsupported` backend.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(alsa_ump)");
    println!("cargo:rustc-check-cfg=cfg(alsa_ump_create)");
    // Cargo exports the dependency's `cargo:KEY=` lines as `DEP_ASOUND_KEY`, on Linux only, where
    // it is a dependency.
    if std::env::var_os("DEP_ASOUND_ALSA_UMP").is_some() {
        println!("cargo:rustc-cfg=alsa_ump");
    }
    if std::env::var_os("DEP_ASOUND_ALSA_UMP_CREATE").is_some() {
        println!("cargo:rustc-cfg=alsa_ump_create");
    }
}
