# tutti-midi-os

[![crates.io](https://img.shields.io/crates/v/tutti-midi-os.svg)](https://crates.io/crates/tutti-midi-os)
[![docs.rs](https://docs.rs/tutti-midi-os/badge.svg)](https://docs.rs/tutti-midi-os)
[![license](https://img.shields.io/crates/l/tutti-midi-os.svg)](#license)

The operating system's MIDI service as a Rust API: list the MIDI ports, read from an input, write
to an output, and publish a virtual UMP Endpoint. Packets are Universal MIDI Packets (UMP), the
packet format of MIDI 2.0, on every platform.

```rust,no_run
let client = tutti_midi_os::Client::open()?;
// The first listing is complete at `Event::Ready`; `next_event` never waits.
while let Some(event) = client.next_event() {
    println!("{event:?}");
}
# Ok::<(), tutti_midi_os::Error>(())
```

| Target | Backend | Publish a virtual Endpoint |
|---|---|---|
| Linux (alsa-lib 1.2.13 or newer, at build time) | ALSA's UMP sequencer | yes |
| macOS | Core MIDI | macOS 15 and later |
| Windows | Windows MIDI Services and WinMM, chosen at run time | no |
| `wasm32-unknown-unknown` | Web MIDI | no |

On macOS 15 and later the system does Endpoint, Function Block and MIDI-CI discovery itself and the
backend reads what it found; it never sends UMP Stream discovery.

On every other target `Client::open` returns `Error::Unsupported`, so the same code compiles
everywhere. The [API documentation](https://docs.rs/tutti-midi-os) has the rest: waiting for
events, the backends, what a port carries, time, errors, features and how to plug in a backend of
your own.

It builds on the specification crates of [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec) (`tutti-ump`), on [tutti-rt](https://github.com/tutti-audio/tutti-rt) and on the bindings of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform), and re-exports `tutti_ump` and `tutti_rt_main_thread`, whose types its API exposes.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
