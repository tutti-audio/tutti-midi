# tutti-midi-device

[![crates.io](https://img.shields.io/crates/v/tutti-midi-device.svg)](https://crates.io/crates/tutti-midi-device)
[![docs.rs](https://docs.rs/tutti-midi-device/badge.svg)](https://docs.rs/tutti-midi-device)
[![license](https://img.shields.io/crates/l/tutti-midi-device.svg)](#license)

This crate holds the sans-IO policy of a MIDI application: the decisions the MIDI specifications leave open, as pure values and state machines. It makes no OS call, starts no thread and reads no clock (the time is an argument).

- `recovery`: the held notes and controllers to release when a link breaks, `NoteKey`, `Sustain`, and the messages that must arrive.
- `identity`: which device is which: the table of devices the OS reports, their identities and the saved listing.
- `bridging`: how a UMP Endpoint is presented and how a peer's declaration is read, and the `MpeMode` a session chooses.
- `clock`: the clock of a sender's JR Timestamps.

It builds on [`tutti-midi1`](https://docs.rs/tutti-midi1), [`tutti-ump`](https://docs.rs/tutti-ump), [`tutti-mpe`](https://docs.rs/tutti-mpe), [`tutti-midi-set`](https://docs.rs/tutti-midi-set), [`tutti-units`](https://docs.rs/tutti-units) and [`tutti-music`](https://docs.rs/tutti-music), so you can use it on its own.

## Features

- `serde`: `Serialize` and `Deserialize` on the values an app stores; a checked type reads back through its check.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
