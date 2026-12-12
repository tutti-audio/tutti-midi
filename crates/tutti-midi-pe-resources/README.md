# tutti-midi-pe-resources

[![crates.io](https://img.shields.io/crates/v/tutti-midi-pe-resources.svg)](https://crates.io/crates/tutti-midi-pe-resources)
[![docs.rs](https://docs.rs/tutti-midi-pe-resources/badge.svg)](https://docs.rs/tutti-midi-pe-resources)
[![license](https://img.shields.io/crates/l/tutti-midi-pe-resources.svg)](#license)

The standard Property Exchange Resources, typed (M2-103 sections 8 to 14, M2-105 to M2-109, M2-111, M2-112, M2-117): ResourceList, DeviceInfo, ChannelList, JSONSchema, the mode, program and controller lists, and State. A `ResourceInitiator` makes checked Get, Set and Subscribe calls, walks paginated lists and keeps the data of a Subscription; a `ResourceResponder` serves a `ResourceStore` and tells subscribers what changes. Like the core they ride on, it does no input or output and reads no clock.

It builds on the Property Exchange core of [`tutti-midi-ci`](https://docs.rs/tutti-midi-ci) (the header, the chunks, the reassembly and the `PeInitiator`).

## Features

- `serde`: `Serialize` and `Deserialize` on `SavedState`, read back through its check.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
