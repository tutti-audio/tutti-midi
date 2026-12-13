# tutti-midi-device

[![crates.io](https://img.shields.io/crates/v/tutti-midi-device.svg)](https://crates.io/crates/tutti-midi-device)
[![docs.rs](https://docs.rs/tutti-midi-device/badge.svg)](https://docs.rs/tutti-midi-device)
[![license](https://img.shields.io/crates/l/tutti-midi-device.svg)](#license)

Tracks the MIDI devices, notes and clocks an application has to handle as connections come and go.

This crate does no input or output. It holds data and answers questions about it, so it works with any MIDI backend. It reads no clock: code that depends on time takes the current time as a `tutti_ump::Instant` argument.

- `recovery` records the notes, pedals and pitch bend a sender has switched on, so you can end them when its connection drops and nothing keeps sounding.
- `identity` lists the devices the operating system reports and matches a device you saved earlier against that list.
- `bridging` builds the UMP Endpoint description your application presents, reads the one a peer sends and names the MPE mode.
- `clock` converts the JR Timestamps of an incoming stream to times on your own clock.

It builds on [`tutti-midi1`](https://docs.rs/tutti-midi1), [`tutti-ump`](https://docs.rs/tutti-ump), [`tutti-mpe`](https://docs.rs/tutti-mpe), [`tutti-midi-set`](https://docs.rs/tutti-midi-set), [`tutti-units`](https://docs.rs/tutti-units) and [`tutti-music`](https://docs.rs/tutti-music), so you can use it on its own.

## Features

- `serde`: `Serialize` and `Deserialize` for `DeviceId`, `DeviceInfo`, `OsPortIdentity`, `WinMmPort`, `PortDirection`, `Learned`, `SavedDevice`, `MpeMode` and `GroupChannelIndex`. A type with a valid range is checked when it is read back.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
