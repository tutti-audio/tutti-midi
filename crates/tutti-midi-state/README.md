# tutti-midi-state

[![crates.io](https://img.shields.io/crates/v/tutti-midi-state.svg)](https://crates.io/crates/tutti-midi-state)
[![docs.rs](https://docs.rs/tutti-midi-state/badge.svg)](https://docs.rs/tutti-midi-state)
[![license](https://img.shields.io/crates/l/tutti-midi-state.svg)](#license)

This crate holds what an instrument and an edge keep on top of `tutti-ump`: the protocol-neutral reading of a packet, the channel state, the held keys and controllers, note keys, Per-Note Management and SysEx8 stream allocation. The Universal System Exclusive messages and MIDI Time Code are [`tutti-universal-sysex`](https://docs.rs/tutti-universal-sysex)'s, the MPE zone layout [`tutti-mpe`](https://docs.rs/tutti-mpe)'s and the MIDI-CI MPE Profile [`tutti-midi-ci-profiles`](https://docs.rs/tutti-midi-ci-profiles)'.

It builds on [`tutti-ump`](https://docs.rs/tutti-ump), [`tutti-midi-set`](https://docs.rs/tutti-midi-set), [`tutti-units`](https://docs.rs/tutti-units) and [`tutti-music`](https://docs.rs/tutti-music).

## Features

- `serde`: `Serialize` and `Deserialize` on the values a project saves.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
