# tutti-midi-ci

[![crates.io](https://img.shields.io/crates/v/tutti-midi-ci.svg)](https://crates.io/crates/tutti-midi-ci)
[![docs.rs](https://docs.rs/tutti-midi-ci/badge.svg)](https://docs.rs/tutti-midi-ci)
[![license](https://img.shields.io/crates/l/tutti-midi-ci.svg)](#license)

This crate holds MIDI-CI, the MIDI 2.0 way for devices to discover each other, agree on profiles and exchange properties.

It is the message codec, the state machines for both ends of a conversation (Discovery, Profile Configuration, Process Inquiry and Property Exchange). The individual Profiles are [`tutti-midi-profiles`](https://docs.rs/tutti-midi-profiles)' and the standard Property Exchange Resources [`tutti-midi-pe-resources`](https://docs.rs/tutti-midi-pe-resources)'. It does no input or output and reads no clock: you hand it the bytes you received and the time, and it says what to send. It builds on [`tutti-ump`](https://docs.rs/tutti-ump) and [`tutti-units`](https://docs.rs/tutti-units), so you can use it on its own.

## Features

- `serde`: `Serialize` and `Deserialize` on the values an app stores; a checked type reads back through its check.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
