# tutti-midi-device

[![crates.io](https://img.shields.io/crates/v/tutti-midi-device.svg)](https://crates.io/crates/tutti-midi-device)
[![docs.rs](https://docs.rs/tutti-midi-device/badge.svg)](https://docs.rs/tutti-midi-device)
[![license](https://img.shields.io/crates/l/tutti-midi-device.svg)](#license)

This crate holds the logic for keeping track of MIDI devices and the UMP Endpoints they declare.

It does no input or output itself: it takes in what the operating system reports and says what changed. It builds on [`tutti-midi1`](https://docs.rs/tutti-midi1), [`tutti-universal-sysex`](https://docs.rs/tutti-universal-sysex), [`tutti-ump`](https://docs.rs/tutti-ump) and [`tutti-units`](https://docs.rs/tutti-units), so you can use it on its own.

## Features

- `serde`: `Serialize` and `Deserialize` on the values an app stores; a checked type reads back through its check.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
