# tutti-midi

[![CI](https://github.com/tutti-audio/tutti-midi/actions/workflows/ci.yml/badge.svg)](https://github.com/tutti-audio/tutti-midi/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](Cargo.toml)

The I/O and policy half of the MIDI 2.0 crates for Rust: the transports that carry the messages the specification crates define, and the note logic an instrument runs over them. The specification crates (the Universal MIDI Packet, System Exclusive, MPE, MIDI-CI, Profiles, Property Exchange Resources, MIDI files and the Network MIDI 2.0 wire format) are in [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec); these crates are built on them. A transport hands your application UMP packets and the time they arrived, and sends the packets you give it; what to do with them (which notes to end when a sender goes away, which device is which) is your application's. `tutti-voicing` answers one such question, for an instrument: what each message does to its voices.

## Scope

This repository holds MIDI policy and I/O: the transports that carry the messages the specifications define (the operating system's ports, a network link, the clock a transport counts in) and the choices over them, among them which voice a note takes. What an application does with a message beyond that is the application's.

It does not hold the specifications' types and state machines, which are in [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec), or the bindings to each operating system's MIDI API, which are in [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform). It has no audio and no DSP.

These crates are built on tutti-midi-spec, tutti-midi-platform (for `tutti-midi-os`), [tutti-rt](https://github.com/tutti-audio/tutti-rt) and [tutti-units](https://github.com/tutti-audio/tutti-units); an application sits above them.

## Crates

| Crate | What it is |
|---|---|
| [`tutti-midi-os`](crates/tutti-midi-os) | The operating system's MIDI service as one safe handle: list the ports, open one for input or output, publish a virtual Endpoint, with `Ump` on every platform. It owns the thread each system needs and joins it. ALSA on Linux, Core MIDI on macOS, Windows MIDI Services and WinMM on Windows, and Web MIDI on the web; every other target refuses `Client::open` by name. |
| [`tutti-midi-time`](crates/tutti-midi-time) | The time of a transport: a clock that counts the program clock as a `tutti_ump::Instant`, and the schedule of the UMP packets of `send_at`. Used by the two crates here; works on the web. |
| [`tutti-network-midi-udp`](crates/tutti-network-midi-udp) | Network MIDI 2.0 over the operating system: a link over a UDP socket that runs its own thread, mDNS publishing and discovery of Hosts, and random nonces from the operating system. Needs `std` and a network; not for `wasm32-unknown-unknown`. |
| [`tutti-voicing`](crates/tutti-voicing) | The note logic of an instrument: what each MIDI message does to its voices (start, steal, release, cut, bend, retune), and which Member Channel each note of an MPE output takes. Pure: no thread, no audio, no allocation after construction. |

## Dependencies

The crates are built on the specification crates of [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec) (`tutti-ump`, `tutti-network-midi`, and for `tutti-voicing` also `tutti-midi1`, `tutti-midi-set`, `tutti-universal-sysex`, `tutti-mpe` and `tutti-midi-ci-profiles`), on
[tutti-units](https://github.com/tutti-audio/tutti-units) (`tutti-units`, and `tutti-music` for `tutti-voicing`) and on [tutti-rt](https://github.com/tutti-audio/tutti-rt) (`tutti-rt-lock`, `tutti-rt-main-thread`, `tutti-rt-metrics`, `tutti-rt-panic`) and, for `tutti-midi-os`, the bindings of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform) (`tutti-alsa`, `tutti-core-midi`, `tutti-winmm`, `tutti-midi-services`). Their types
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
