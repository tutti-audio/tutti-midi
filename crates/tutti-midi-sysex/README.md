# tutti-midi-sysex

[![crates.io](https://img.shields.io/crates/v/tutti-midi-sysex.svg)](https://crates.io/crates/tutti-midi-sysex)
[![docs.rs](https://docs.rs/tutti-midi-sysex/badge.svg)](https://docs.rs/tutti-midi-sysex)
[![license](https://img.shields.io/crates/l/tutti-midi-sysex.svg)](#license)

The MIDI 1.0 Universal System Exclusive family, read from and written to SysEx7 messages of `tutti-ump`: Device Inquiry (Identity), General MIDI and General MIDI 2 System On, Master Volume, Balance and Tuning, MIDI Time Code (Full Message, Cueing and User Bits, with the Quarter Frame pieces and frame rates), MIDI Machine Control (RP-013), the MIDI Tuning Standard, MIDI Show Control, the Sample Dump Standard and its extensions, File Dump and Notation Information. The `read` module holds the 7-bit and 14-bit field readers the Universal grammars are built from.

Specifications: the MIDI 1.0 Detailed Specification, MIDI Time Code, RP-013 (MMC), the MIDI Tuning Updated Specification (CA-020, CA-021, CA-025), MIDI Show Control 1.1.1, CA-019 (Sample Dump extensions) and General MIDI 2 (section 4.9).

It builds on [`tutti-ump`](https://docs.rs/tutti-ump), [`tutti-midi-set`](https://docs.rs/tutti-midi-set), [`tutti-units`](https://docs.rs/tutti-units) and [`tutti-music`](https://docs.rs/tutti-music). `no_std` with `alloc`; reading and writing allocate nothing.

## Features

- `serde`: `Serialize` and `Deserialize` on the values a project saves (time codes, frame rates and tuning values).

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
