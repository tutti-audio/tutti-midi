# tutti-midi-connection

[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](https://github.com/tutti-audio/tutti-midi/blob/main/Cargo.toml)

Keep MIDI keyboards and synthesizers connected while they are unplugged and plugged in again.

- Listen to one keyboard, or to all of them, also those that are plugged in later.
- Send notes to a synthesizer, now or at a time you choose.
- Know when a device comes, goes, is missing, or is in use by another program.
- Save the user's choice and find the same device after a restart.
- Make a port of your program that other programs see (Linux and macOS).

It is built on [`tutti-midi-os`](https://github.com/tutti-audio/tutti-midi/blob/main/crates/tutti-midi-os), and works on Linux, macOS, Windows and in web pages.

In a web page the browser asks the user for access, there is no blocking `recv` (await `ready()`
instead), and the functions of connections need not be `Send`.

## Example

The crate is not on crates.io yet, so depend on it from git:

```toml
[dependencies]
tutti-midi-connection = { git = "https://github.com/tutti-audio/tutti-midi" }
```

Play all keyboards on the synthesizer whose name is given, for a minute:

```rust,no_run
use std::{thread, time::Duration};
use tutti_midi_connection::{InputConfig, InputEvent, OutputConfig, Ports};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ports = Ports::open()?;
    ports.ready().recv_timeout(Duration::from_secs(2))?;
    // Do not name a port that also sends to this program, such as a loopback: each note would
    // come back and be sent again.
    let name = std::env::args().nth(1).ok_or("the name of a synthesizer is missing")?;
    let mut outputs = ports.list().into_iter().filter(|port| port.direction.is_output());
    let synth = outputs.find(|port| port.name.contains(&name));
    let synth = synth.ok_or("no such MIDI output")?;
    println!("playing {}", synth.name);
    let config = OutputConfig::port(&synth);
    let synth = ports.connect_output(config, |event| println!("{event:?}"));
    let _keyboards = ports.connect_input(InputConfig::default(), move |event| {
        if let InputEvent::Received { packet, at, .. } = event {
            // While the device is unplugged, what is played is dropped.
            let _ = synth.send_at(at, &[packet]);
        }
    });
    thread::sleep(Duration::from_secs(60));
    Ok(())
}
```

The [documentation of the crate](https://github.com/tutti-audio/tutti-midi/blob/main/crates/tutti-midi-connection/src/lib.rs) says more. It needs Rust
1.100 or newer. Build the pages with `cargo doc --open -p tutti-midi-connection`.

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi/blob/main/LICENSE-APACHE) or
[MIT license](https://github.com/tutti-audio/tutti-midi/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
