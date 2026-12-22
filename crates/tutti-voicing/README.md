# tutti-voicing

[![crates.io](https://img.shields.io/crates/v/tutti-voicing.svg)](https://crates.io/crates/tutti-voicing)
[![docs.rs](https://docs.rs/tutti-voicing/badge.svg)](https://docs.rs/tutti-voicing)
[![license](https://img.shields.io/crates/l/tutti-voicing.svg)](#license)

The note logic of an instrument: what a synthesizer or a sampler does with each MIDI message before it makes sound. A `VoiceAllocator` reads a channel voice message and answers with commands: start a voice (stealing one when all are busy), release it, cut it, or move its pitch. It reads the pedals, the channel controllers and registered parameters, the MIDI 2.0 per-note controllers, the MIDI Tuning Standard and the Universal System Exclusive messages an instrument hears. `mpe::Sender` is the other direction: which Member Channel of an MPE output each note takes, and what that channel is sent.

It makes no sound, has no audio and starts no thread, and after construction it allocates nothing. Its own code is `no_std` with `alloc`, but a target with no `std` cannot build it: `tutti-midi-ci-profiles`, whose MPE zones `mpe::Sender` takes, needs `std`.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
