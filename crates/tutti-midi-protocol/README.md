# tutti-midi-protocol

[![crates.io](https://img.shields.io/crates/v/tutti-midi-protocol.svg)](https://crates.io/crates/tutti-midi-protocol)
[![docs.rs](https://docs.rs/tutti-midi-protocol/badge.svg)](https://docs.rs/tutti-midi-protocol)
[![license](https://img.shields.io/crates/l/tutti-midi-protocol.svg)](#license)

This crate holds what an instrument and an edge keep on top of `tutti-ump`: the protocol-neutral reading of a packet, the channel state, the held keys and controllers, note keys, Per-Note Management and SysEx8 stream allocation, and the zones of the MIDI-CI MPE Profile (M2-120). The Universal System Exclusive messages and MIDI Time Code are [`tutti-midi-sysex`](https://docs.rs/tutti-midi-sysex)'s and the MPE 1.1 zone layout [`tutti-midi-mpe`](https://docs.rs/tutti-midi-mpe)'s.

It builds on [`tutti-ump`](https://docs.rs/tutti-ump), [`tutti-midi-set`](https://docs.rs/tutti-midi-set), [`tutti-midi-mpe`](https://docs.rs/tutti-midi-mpe), [`tutti-units`](https://docs.rs/tutti-units) and [`tutti-music`](https://docs.rs/tutti-music).

## Features

- `serde`: `Serialize` and `Deserialize` on the values a project saves.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
