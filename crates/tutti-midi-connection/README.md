# tutti-midi-connection

[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](https://github.com/tutti-audio/tutti-midi/blob/main/Cargo.toml)

Keep MIDI keyboards connected while they are unplugged and plugged in again.

- Listen to one keyboard, or to all of them, also those that are plugged in later.
- Know when one comes, goes, or is in use by another program.
- Save the user's choice and find the same keyboard after a restart.

It is built on [`tutti-midi-os`](https://github.com/tutti-audio/tutti-midi/blob/main/crates/tutti-midi-os), and works on Linux, macOS and Windows.

## Example

The crate is not on crates.io yet, so depend on it from git:

```toml
[dependencies]
tutti-midi-connection = { git = "https://github.com/tutti-audio/tutti-midi" }
```

Print what happens on all keyboards for a minute:

```rust,no_run
use std::{thread, time::Duration};
use tutti_midi_connection::{InputConfig, Ports};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ports = Ports::open()?;
    let _keyboards = ports.connect_input(InputConfig::default(), |event| println!("{event:?}"));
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
