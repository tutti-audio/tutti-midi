# tutti-midi-set

[![crates.io](https://img.shields.io/crates/v/tutti-midi-set.svg)](https://crates.io/crates/tutti-midi-set)
[![docs.rs](https://docs.rs/tutti-midi-set/badge.svg)](https://docs.rs/tutti-midi-set)
[![license](https://img.shields.io/crates/l/tutti-midi-set.svg)](#license)

`MidiSet`, a `Copy` bit set over the members of one small, numbered MIDI range (the sixteen channels or groups, the thirty-two Function Blocks, the 128 notes, the 256 SysEx8 Stream IDs), and `MidiSlot`, the trait a member implements to name its slot. No MIDI specification defines it: it is the container the MIDI crates share.

It builds on [`tutti-ump`](https://docs.rs/tutti-ump), whose slot types it implements `MidiSlot` for. `no_std`, no allocation.

## Features

- `serde`: `Serialize` and `Deserialize` on `MidiSet`; a set is its bits.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
