# tutti-midi

[![CI](https://github.com/tutti-audio/tutti-midi/actions/workflows/ci.yml/badge.svg)](https://github.com/tutti-audio/tutti-midi/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](Cargo.toml)

The policy and I/O half of the MIDI 2.0 crates for Rust: what an application does with the messages the specification crates define, and the code that talks to the operating system. The specification crates (the Universal MIDI Packet, System Exclusive, MPE, MIDI-CI, Profiles, Property Exchange Resources, MIDI files and the Network MIDI 2.0 wire format) are in [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec); these crates are built on them. The crates take bytes and the time and say what to send, except `tutti-midi-network-udp`, which opens sockets.

## Crates

| Crate | What it is |
|---|---|
| [`tutti-midi-state`](crates/tutti-midi-state) | Held keys and controllers, note keys, channel state, Per-Note Management and SysEx8 stream allocation. |
| [`tutti-midi-device`](crates/tutti-midi-device) | Keeps track of MIDI devices and the UMP Endpoints they declare, and says what changed. |
| [`tutti-midi-network-udp`](crates/tutti-midi-network-udp) | Network MIDI 2.0 over the operating system: the UDP socket loop, mDNS discovery and OS random nonces. Needs `std` and a network; not for `wasm32-unknown-unknown`. |

## Dependencies

The crates are built on the specification crates of [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec) (`tutti-ump`, `tutti-midi-set`, `tutti-midi-sysex`, `tutti-midi-mpe`, `tutti-midi-ci`, `tutti-midi-profiles`, `tutti-midi-network`) and on
[tutti-units](https://github.com/tutti-audio/tutti-units) (`tutti-units` and `tutti-music`). Their types
appear in these crates' signatures, so use the same versions. All are git dependencies pinned by revision until they are on
crates.io, and crates.io refuses a crate with a git dependency, so these crates are published after them (release-plz
publishes in dependency order).

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
