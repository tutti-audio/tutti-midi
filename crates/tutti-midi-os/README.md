# tutti-midi-os

[![crates.io](https://img.shields.io/crates/v/tutti-midi-os.svg)](https://crates.io/crates/tutti-midi-os)
[![docs.rs](https://docs.rs/tutti-midi-os/badge.svg)](https://docs.rs/tutti-midi-os)
[![license](https://img.shields.io/crates/l/tutti-midi-os.svg)](#license)

The operating system's MIDI service as one safe handle: list the ports, open one for input or output, and publish a virtual UMP Endpoint, with `Ump` on every platform.

**This release: ALSA on Linux.** Core MIDI, Windows MIDI Services, WinMM and Web MIDI follow; on every other target `Client::open` ends with `Error::Unsupported`, so the one public surface compiles everywhere. Linux needs alsa-lib 1.2.13 or newer when the crate is built (`libasound2-dev` and `pkg-config`); without it the crate still builds, and `Client::open` ends with `Error::Unsupported`, naming the reason. The settings and features only those backends read have no effect yet, and their documentation says so.

- `Client::open` (or `Builder` for the settings) returns the handle. It lists the ports the system offers (`Client::ports`), reports ports that appear or vanish (`Client::next_event`: `Event::Present`, `Event::Gone`, and `Event::Ready` when the first listing is complete), and opens them: `Client::open_input` gives an `Input` whose `next_event` returns each `Arrival` (the packet and the time it arrived), `Client::open_output` an `Output` that sends now (`send`) or at a time of the client's clock (`send_at`), and `Client::publish` a `VirtualEndpoint`, a virtual Endpoint other applications see.
- It owns the thread each system needs and starts none for the application: ALSA's poll loop, Core MIDI's run loop, WinMM's list and timed sends. The thread is named `tutti-midi-os`, asks for high priority where it reads input, and is joined by `Client::close` and when the last of the client and its handles drops. Nothing about it is in the API. `next_event` never waits, and `Builder::notify` sets a hook that says something may be waiting.
- It speaks UMP. ALSA, Core MIDI and Windows MIDI Services are UMP native; WinMM and Web MIDI speak MIDI 1.0 bytes, which the crate packs into UMP Message Types 0x1, 0x2 and 0x3 and back. It never translates MIDI 2.0 to or from MIDI 1.0 (M2-104 Appendix D): a packet with no MIDI 1.0 form sent to a MIDI 1.0 port is refused by name.
- It does not decide what a port is for. Which device is which across restarts (`Port::identity`), recovery of held notes, MIDI-CI and negotiation are the application's, or the specification crates'.

| Target | Backend | Publish | Release |
|---|---|---|---|
| Linux (alsa-lib 1.2.13 or newer, at build time) | ALSA's UMP sequencer | yes | this one |
| macOS | Core MIDI | macOS 15 and later | next |
| Windows | Windows MIDI Services and WinMM | no | to follow |
| `wasm32-unknown-unknown` | Web MIDI | no | to follow |

It builds on the specification crates of [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec) (`tutti-ump`), on [tutti-rt](https://github.com/tutti-audio/tutti-rt) and on the bindings of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform), and re-exports `tutti_ump` and `tutti_rt_main_thread`, whose types its API exposes.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
