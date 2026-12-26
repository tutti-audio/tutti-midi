# tutti-midi-os

[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](https://github.com/tutti-audio/tutti-midi/blob/main/Cargo.toml)

Talk to the MIDI keyboards, synthesizers and other music devices connected to a computer.

- List the devices, and notice when one is plugged in or unplugged.
- Receive the notes played on a keyboard, and the knobs turned on a controller.
- Send notes to a synthesizer, now or at a set time.
- Appear as a device that other applications connect to (Linux and macOS).
- One API on Linux, macOS, Windows and web browsers, with MIDI 1.0 and MIDI 2.0.

## Example

The crate is not on crates.io yet, so depend on it from git:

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

## More

- The [documentation of the crate](https://github.com/tutti-audio/tutti-midi/blob/main/crates/tutti-midi-os/src/lib.rs) shows how to send notes
  and what each platform needs. Build it with `cargo doc --open -p tutti-midi-os`.
- Building on Linux needs `libasound2-dev` and `pkg-config`, and alsa-lib 1.2.13 or newer.
- macOS needs version 15 or later.
- Needs Rust 1.100 or newer.
- To work on the crate, see [CONTRIBUTING.md](https://github.com/tutti-audio/tutti-midi/blob/main/CONTRIBUTING.md).

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi/blob/main/LICENSE-APACHE) or
[MIT license](https://github.com/tutti-audio/tutti-midi/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
