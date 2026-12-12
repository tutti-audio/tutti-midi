# tutti-midi-profiles

[![crates.io](https://img.shields.io/crates/v/tutti-midi-profiles.svg)](https://crates.io/crates/tutti-midi-profiles)
[![docs.rs](https://docs.rs/tutti-midi-profiles/badge.svg)](https://docs.rs/tutti-midi-profiles)
[![license](https://img.shields.io/crates/l/tutti-midi-profiles.svg)](#license)

The individual MIDI-CI Profile specifications, over the Profile Configuration mechanism of [`tutti-midi-ci`](https://docs.rs/tutti-midi-ci): the Default Control Change Mapping Profile (M2-113), the General MIDI 2 Function Block and Single Channel Profiles (M2-118, M2-119), the MPE Profile (M2-120), the Drawbar Organ and Rotary Speaker Profiles (M2-121, M2-122), the Note On Orchestral Articulation Profile (M2-123) and the Default Drum Note Map Profile (M2-125), with the Profile Details Reply each defines and the gain curves of the drum and organ Profiles. The MPE Profile's rule that enabled zones share no Channel (M2-120 section 3.4) is a `ProfileRule` that `tutti-midi-ci`'s device asks.

It builds on [`tutti-midi-ci`](https://docs.rs/tutti-midi-ci), [`tutti-midi-mpe`](https://docs.rs/tutti-midi-mpe), [`tutti-midi-set`](https://docs.rs/tutti-midi-set), [`tutti-ump`](https://docs.rs/tutti-ump) and [`tutti-units`](https://docs.rs/tutti-units).

## Features

- `serde`: `Serialize` and `Deserialize` on the MPE Profile's zones and features, each checked as it is read back.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
