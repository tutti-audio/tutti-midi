# tutti-midi

[![CI](https://github.com/tutti-audio/tutti-midi/actions/workflows/ci.yml/badge.svg)](https://github.com/tutti-audio/tutti-midi/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](Cargo.toml)

MIDI 2.0 for Rust: translating between MIDI 1.0 and MIDI 2.0, MIDI-CI, device and endpoint tracking, MIDI files and Network MIDI 2.0. The crates take bytes and the time and say what to send; none of them opens a MIDI port.

## Crates

| Crate | What it is |
|---|---|
| [`tutti-midi-set`](crates/tutti-midi-set) | `MidiSet`, a bit set over the members of one small numbered MIDI range (channels, groups, notes, Function Blocks, Stream IDs), and the `MidiSlot` trait. No MIDI specification defines it. |
| [`tutti-midi-sysex`](crates/tutti-midi-sysex) | MIDI 1.0 Universal System Exclusive: Identity, General MIDI System On, MIDI Time Code, Machine Control, Tuning, Show Control, Sample Dump, File Dump, Notation. |
| [`tutti-midi-mpe`](crates/tutti-midi-mpe) | MIDI Polyphonic Expression (RP-053 / M1-100): the zone layout, the Configuration Message and the pitch bend sensitivity. |
| [`tutti-midi-state`](crates/tutti-midi-state) | Held keys and controllers, note keys, channel state, Per-Note Management and SysEx8 stream allocation. |
| [`tutti-midi-ci`](crates/tutti-midi-ci) | MIDI-CI: the message codec, the Discovery, Profile Configuration, Process Inquiry and Property Exchange state machines. |
| [`tutti-midi-pe-resources`](crates/tutti-midi-pe-resources) | The standard Property Exchange Resources, typed, with a checked initiator and a responder. |
| [`tutti-midi-profiles`](crates/tutti-midi-profiles) | The individual MIDI-CI Profiles: Default Control Change Mapping, GM2, Drawbar Organ, Rotary Speaker, Default Drum Note Map, Orchestral Articulation and MPE. |
| [`tutti-midi-device`](crates/tutti-midi-device) | Keeps track of MIDI devices and the UMP Endpoints they declare, and says what changed. |
| [`tutti-midi-file`](crates/tutti-midi-file) | Reads and writes Standard MIDI Files and MIDI 2.0 Clip Files. |
| [`tutti-midi-network`](crates/tutti-midi-network) | Network MIDI 2.0 (M2-124): the wire format and the Client and Host session machines, sans-IO. |
| [`tutti-midi-network-udp`](crates/tutti-midi-network-udp) | Network MIDI 2.0 over the operating system: the UDP socket loop, mDNS discovery and OS random nonces. Needs `std` and a network; not for `wasm32-unknown-unknown`. |
| [`tutti-midi-derive`](crates/tutti-midi-derive) | Derive macros the other crates use; depend on them, not on this. |

`tutti-midi-test-support` (in `testing/`) holds test helpers and is not published.

## Dependencies

The crates are built on the packets and values of two sibling repositories:
[tutti-ump](https://github.com/tutti-audio/tutti-ump) (`tutti-ump`, the Universal MIDI Packet) and
[tutti-units](https://github.com/tutti-audio/tutti-units) (`tutti-units`, `tutti-music` and `tutti-tempo`). Their types
appear in these crates' signatures, so use the same versions. Both are git dependencies pinned by revision until they are on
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
