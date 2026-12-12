# tutti-midi-file

[![crates.io](https://img.shields.io/crates/v/tutti-midi-file.svg)](https://crates.io/crates/tutti-midi-file)
[![docs.rs](https://docs.rs/tutti-midi-file/badge.svg)](https://docs.rs/tutti-midi-file)
[![license](https://img.shields.io/crates/l/tutti-midi-file.svg)](#license)

This crate reads and writes MIDI files: Standard MIDI Files (.mid) and MIDI 2.0 Clip Files (.midi2).

Each kind of file is its own type, read from an `impl Read` and written to an `impl Write`, and written back without losing data, including SysEx and meta events.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
