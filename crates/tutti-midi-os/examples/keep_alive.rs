//! Keeps macOS's MIDI server running while tests run. It does nothing on other systems.
//!
//! It makes a Core MIDI client, prints `client ready`, and waits until standard input closes or
//! the process is killed.
//!
//! macOS's MIDI server exits a few seconds after its last client and is started by the next
//! connection, and a process that connects as it starts or exits gets -304 from every call. An app
//! keeps its client for as long as it runs, so the server stays up: run this beside a test run to
//! give the tests the same footing (`.github/workflows/ci.yml`, job `macos`).

#[cfg(target_os = "macos")]
fn main() {
    use std::io::Read;

    let _client = tutti_core_midi::Client::new("tutti-midi-os-keep-alive", |_| {})
        .expect("create the Core MIDI client");
    println!("client ready");
    // Reads until the other end of standard input closes.
    std::io::stdin().lock().bytes().for_each(drop);
}

#[cfg(not(target_os = "macos"))]
fn main() {}
