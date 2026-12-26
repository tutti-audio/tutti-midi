# tutti-midi-time

[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](https://github.com/tutti-audio/tutti-midi/blob/main/Cargo.toml)

Keep MIDI packets until it is time to send them.

- Read the time as microseconds since your program's transport started.
- Keep packets to be sent later, and get them back in time order.
- Refuse a packet when the queue is full, and give it back.
- Works on the web.

This is a building block for writing a MIDI transport. To send to the computer's MIDI ports,
use [`tutti-midi-os`](https://github.com/tutti-audio/tutti-midi/blob/main/crates/tutti-midi-os), which has this built in.

## Example

```toml
[dependencies]
tutti-midi-time = { git = "https://github.com/tutti-audio/tutti-midi" }
tutti-ump = { git = "https://github.com/tutti-audio/tutti-midi-spec", rev = "d361eac8f261bba60dfaf7f31cbbe60b7934d824" }
```

The `rev` must be the one in this repository's [`Cargo.toml`](https://github.com/tutti-audio/tutti-midi/blob/main/Cargo.toml), or Cargo builds two
copies of `tutti-ump` whose types do not match.

A note to be sent one second from now:

```rust
use std::time::Duration;
use tutti_midi_time::{Clock, Schedule};
use tutti_ump::Ump;

fn main() {
    let clock = Clock::new();
    let mut schedule: Schedule = Schedule::new(8); // room for 8 packets

    // Middle C pressed, as a MIDI 2.0 packet.
    let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let later = clock.now() + Duration::from_secs(1);
    schedule.push(later, (), &[note_on]).unwrap();

    // Not yet.
    assert!(schedule.take_due(clock.now()).is_none());
    // Your loop sleeps until `deadline`, then takes what is due and sends it.
    assert_eq!(schedule.deadline(), Some(later));
    assert_eq!(schedule.take_due(later).unwrap().packets, [note_on]);
}
```

The [documentation of the crate](https://github.com/tutti-audio/tutti-midi/blob/main/crates/tutti-midi-time/src/lib.rs) says more. It needs Rust
1.100 or newer. Build the pages with `cargo doc --open -p tutti-midi-time`.

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi/blob/main/LICENSE-APACHE) or
[MIT license](https://github.com/tutti-audio/tutti-midi/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
