# tutti-midi-time

[![crates.io](https://img.shields.io/crates/v/tutti-midi-time.svg)](https://crates.io/crates/tutti-midi-time)
[![docs.rs](https://docs.rs/tutti-midi-time/badge.svg)](https://docs.rs/tutti-midi-time)
[![license](https://img.shields.io/crates/l/tutti-midi-time.svg)](#license)

The time of a MIDI 2.0 transport: a `Clock` that reads the program clock as a `tutti_ump::Instant` counted from the moment the clock was made, and a `Schedule` of UMP packets that wait for an `Instant`, for the `send_at` of a transport.

A schedule hands back what is due, earliest first, and nothing before its time:

```rust
use tutti_midi_time::{Clock, Schedule};
use tutti_ump::{Instant, Ump};

let clock = Clock::new();
let mut schedule: Schedule = Schedule::new(8);
let packet = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
let later = Instant::from_micros(clock.now().as_micros() + 1_000_000);
schedule.push(later, (), &[packet]).unwrap();
assert!(schedule.take_due(clock.now()).is_none());
assert_eq!(schedule.take_due(later).unwrap().packets, [packet]);
```

It is used by [`tutti-midi-os`](https://docs.rs/tutti-midi-os) and [`tutti-network-midi-udp`](https://docs.rs/tutti-network-midi-udp). It works on the web, where the program clock is the browser's.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
