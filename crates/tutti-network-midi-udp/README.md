# tutti-network-midi-udp

[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](https://github.com/tutti-audio/tutti-midi/blob/main/Cargo.toml)

Play MIDI from one device to another over a network.

- Join another device over Wi-Fi or cable, or let others join you (Network MIDI 2.0).
- Send notes now or at a set time, and receive them.
- Find the devices on your local network without typing addresses.
- Ask for a password, and repeat data on a network that loses packets.

## Example

The crate is not on crates.io yet, so depend on it from git:

```toml
[dependencies]
tutti-network-midi-udp = { git = "https://github.com/tutti-audio/tutti-midi" }
```

Join another device on the network and play middle C on it. The device you join is the *Host*,
and your program is the *Client*. Put your Host's address in place of the one here:

```rust,no_run
use std::sync::mpsc;
use tutti_network_midi_udp::Builder;
use tutti_network_midi_udp::tutti_network_midi::{EndpointIdentity, Event};
use tutti_network_midi_udp::tutti_ump::Ump;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The link calls this function when an event may be waiting.
    let (wake, woken) = mpsc::sync_channel(1);
    // Your name, and an identifier of this device, as the Host sees them.
    let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    let link = Builder::new()
        .notify(move || {
            let _ = wake.try_send(());
        })
        .connect("192.168.1.20:5673", identity)?;

    // Wait for the Host to accept.
    loop {
        match link.next_event().map(|arrival| arrival.event) {
            Some(Event::Established { .. }) => break,
            Some(Event::Closed { reason, .. }) => {
                return Err(format!("the Host said no: {reason:?}").into());
            }
            Some(_) => {}
            None => {
                if let Some(error) = link.error() {
                    return Err(error.into());
                }
                woken.recv()?;
            }
        }
    }

    // Note On, then Note Off, for middle C (MIDI 1.0 messages in MIDI 2.0 packets).
    link.send(&[Ump::masked([0x2090_3C64, 0, 0, 0])])?;
    link.send(&[Ump::masked([0x2080_3C00, 0, 0, 0])])?;
    // Says goodbye to the Host and stops the link's thread.
    link.close();
    Ok(())
}
```

## More

- The [documentation of the crate](https://github.com/tutti-audio/tutti-midi/blob/main/crates/tutti-network-midi-udp/src/lib.rs) shows how to be
  the Host. Build it with `cargo doc --open -p tutti-network-midi-udp`.
- It needs `std` and a network, so it does not build for `wasm32-unknown-unknown`.
- Needs Rust 1.100 or newer.

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi/blob/main/LICENSE-APACHE) or
[MIT license](https://github.com/tutti-audio/tutti-midi/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
