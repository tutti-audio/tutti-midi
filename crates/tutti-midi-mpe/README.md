# tutti-midi-mpe

[![crates.io](https://img.shields.io/crates/v/tutti-midi-mpe.svg)](https://crates.io/crates/tutti-midi-mpe)
[![docs.rs](https://docs.rs/tutti-midi-mpe/badge.svg)](https://docs.rs/tutti-midi-mpe)
[![license](https://img.shields.io/crates/l/tutti-midi-mpe.svg)](#license)

MIDI Polyphonic Expression over `tutti-ump`: the MPE 1.1 zone layout (RP-053, MIDI Manufacturers Association M1-100), the MPE Configuration Message that declares a zone (RPN 6), the master and member pitch bend sensitivity (`PitchBendSensitivity`, RPN 0/0 and 0/7) and the channel layout that MPE 1.1 zones and the MIDI-CI MPE Profile's zones share. The MIDI-CI MPE Profile itself (M2-120) is `tutti-midi-profiles`'.

It builds on [`tutti-ump`](https://docs.rs/tutti-ump) and [`tutti-units`](https://docs.rs/tutti-units). `no_std` with `alloc`.

## Features

- `serde`: `Serialize` and `Deserialize` on the values a project saves, each checked as it is read back.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
