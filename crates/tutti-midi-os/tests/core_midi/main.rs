//! The Core MIDI backend against the system's MIDI server, with another process for the peer.
//!
//! A process has one Core MIDI client, so a peer is another process: a copy of this binary started
//! with `--peer`, which makes a virtual source or destination through `tutti-core-midi` and is told
//! what to send over its standard input. The cases run on `main()`, the process's main thread (the
//! default harness runs each on a worker thread), and the binary answers `--list` and a case name as
//! libtest does, so nextest runs each case in a process of its own: each case opens the one client of
//! its process.
//!
//! Run beside the keep-alive client (`examples/keep_alive.rs`), as an app would: the MIDI server
//! stays up while a client does. No case asserts a time: a wait is for an event, with a generous bound
//! that only guards a hang.

#[cfg(target_os = "macos")]
mod cases;
#[cfg(target_os = "macos")]
mod peer;
#[cfg(target_os = "macos")]
mod support;

#[cfg(target_os = "macos")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--peer") {
        peer::run(&args[1..]);
        return;
    }
    support::run_cases(&args, cases::ALL);
}

#[cfg(not(target_os = "macos"))]
fn main() {}
