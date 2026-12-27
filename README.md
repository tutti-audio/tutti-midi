# tutti-midi

[![CI](https://github.com/tutti-audio/tutti-midi/actions/workflows/ci.yml/badge.svg)](https://github.com/tutti-audio/tutti-midi/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](Cargo.toml)

Talk to MIDI keyboards, synthesizers and other music devices from Rust programs, on a cable or
over a network.

- Receive the notes played on a keyboard, and send notes to a synthesizer.
- Notice when a device is plugged in or unplugged.
- Play MIDI from one computer to another over the network.
- MIDI 1.0 and MIDI 2.0, on Linux, macOS, Windows and web browsers.

## Example

The crates are not on crates.io yet, so depend on them from git:

```toml
[dependencies]
tutti-midi-os = { git = "https://github.com/tutti-audio/tutti-midi" }
```

Print every note you press on the first MIDI keyboard:

```rust,no_run
use std::sync::mpsc;
use tutti_midi_os::tutti_ump::Message;
use tutti_midi_os::{Builder, Event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The crate calls this function when there may be something to read.
    let (wake, woken) = mpsc::sync_channel(1);
    let client = Builder::new()
        .notify(move || {
            let _ = wake.try_send(());
        })
        .open()?;

    // The ports are listed after `open` returns. `Ready` says the list is complete.
    while !std::iter::from_fn(|| client.next_event()).any(|event| event == Event::Ready) {
        if let Some(error) = client.error() {
            return Err(error.into());
        }
        woken.recv()?;
    }

    // An input is a port the computer reads from.
    let port = client
        .ports()
        .into_iter()
        .find(|port| port.direction.is_input())
        .ok_or("no MIDI input")?;
    println!("listening to {}", port.name);
    let input = client.open_input(&port)?;

    loop {
        while let Some(arrival) = input.next_event() {
            if let Ok(message) = Message::try_from(arrival.ump)
                && let Some((_channel, note)) = message.started_note()
            {
                // 60 is middle C.
                println!("note {} pressed", note.get());
            }
        }
        // Unplugging the keyboard ends the input with an error.
        if let Some(error) = input.error() {
            return Err(error.into());
        }
        woken.recv()?;
    }
}
```

On Linux the first input may be the system's "Midi Through" port, which plays nothing by
itself. The [`monitor` example](https://github.com/tutti-audio/tutti-midi/blob/main/crates/tutti-midi-os/examples/monitor.rs)
takes a port name.

## The crates

| Looking for | Use |
|---|---|
| The MIDI devices of this computer: list them, receive from them, send to them, or appear as one | [`tutti-midi-os`](crates/tutti-midi-os) |
| MIDI from a keyboard, or from all of them, that goes on when one is unplugged and plugged in again | [`tutti-midi-connection`](crates/tutti-midi-connection) |
| MIDI over a network (Network MIDI 2.0): join a device, be joined, find devices | [`tutti-network-midi-udp`](crates/tutti-network-midi-udp) |
| A clock and a queue for sending packets on time, to build your own way of carrying MIDI | [`tutti-midi-time`](crates/tutti-midi-time) |

## Good to know

The messages themselves (packets, MIDI files, MPE, MIDI-CI and more) are in
[tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec). These crates carry them.

Building on Linux needs `libasound2-dev` and `pkg-config`, for `tutti-midi-os`. The network
crate does not run in a web browser.

Read a crate's documentation with `cargo doc --open -p tutti-midi-os` (or the other two names).

Rust 1.100 or later; that minimum is raised only in a minor release. To work on this
repository, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
