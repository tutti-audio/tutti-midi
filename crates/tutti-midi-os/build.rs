//! Turns what decides a backend into this crate's cfgs.
//!
//! - `alsa_backend`: `tutti-alsa` is an empty crate unless alsa-lib is 1.2.10 or newer, and it
//!   records a UMP Endpoint of its own only from 1.2.13. It passes both probes to the crates that
//!   depend on it as `DEP_ASOUND_ALSA_UMP` and `DEP_ASOUND_ALSA_UMP_CREATE`. This crate's ALSA
//!   backend, which publishes Endpoints, is built under `cfg(alsa_backend)`, set when alsa-lib is
//!   1.2.13 or newer; without it the target has the `Unsupported` backend.
//! - `web_backend`: the Web MIDI backend, built on `wasm32-unknown-unknown`.
//! - `services_backend` and `winmm_backend`: the Windows backends, each built on Windows when its
//!   cargo feature is on. Both may be set; the application chooses between them when it opens.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(alsa_backend)");
    println!("cargo:rustc-check-cfg=cfg(services_backend)");
    println!("cargo:rustc-check-cfg=cfg(winmm_backend)");
    println!("cargo:rustc-check-cfg=cfg(web_backend)");
    // Cargo exports the dependency's `cargo:KEY=` lines as `DEP_ASOUND_KEY`, on Linux only, where
    // it is a dependency.
    if std::env::var_os("DEP_ASOUND_ALSA_UMP").is_some()
        && std::env::var_os("DEP_ASOUND_ALSA_UMP_CREATE").is_some()
    {
        println!("cargo:rustc-cfg=alsa_backend");
    }
    // A build script is built for the host, so the target is read from the environment.
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    if windows && std::env::var_os("CARGO_FEATURE_MIDI_SERVICES").is_some() {
        println!("cargo:rustc-cfg=services_backend");
    }
    if windows && std::env::var_os("CARGO_FEATURE_WINMM").is_some() {
        println!("cargo:rustc-cfg=winmm_backend");
    }
    let arch_is_wasm32 = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|arch| arch == "wasm32");
    let os_is_unknown = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "unknown");
    if arch_is_wasm32 && os_is_unknown {
        println!("cargo:rustc-cfg=web_backend");
    }
}
