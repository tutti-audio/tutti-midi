# tutti-midi-protocol

[![crates.io](https://img.shields.io/crates/v/tutti-midi-protocol.svg)](https://crates.io/crates/tutti-midi-protocol)
[![docs.rs](https://docs.rs/tutti-midi-protocol/badge.svg)](https://docs.rs/tutti-midi-protocol)
[![license](https://img.shields.io/crates/l/tutti-midi-protocol.svg)](#license)

This crate translates between MIDI 1.0 and MIDI 2.0 messages, for example turning a 7-bit note velocity into MIDI 2.0's 16 bits, and combining bank select, RPN and NRPN sequences into single messages.

It builds on [`tutti-ump`](https://docs.rs/tutti-ump), [`tutti-units`](https://docs.rs/tutti-units) and [`tutti-music`](https://docs.rs/tutti-music), so you can use it on its own wherever you handle both protocols.

## Features

- `serde`: `Serialize` and `Deserialize` on the values a project saves.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
