# tutti-network-midi-udp

[![crates.io](https://img.shields.io/crates/v/tutti-network-midi-udp.svg)](https://crates.io/crates/tutti-network-midi-udp)
[![docs.rs](https://docs.rs/tutti-network-midi-udp/badge.svg)](https://docs.rs/tutti-network-midi-udp)
[![license](https://img.shields.io/crates/l/tutti-network-midi-udp.svg)](#license)

Send and receive MIDI 2.0 messages between two devices over a network, with Network MIDI 2.0, which runs over UDP and is specified by M2-124. One device is the *Host* and listens for connections; the other is the *Client* and invites the Host to a *Session*. A `NetworkLink` is one end of that connection. `mdns::Browser` finds Hosts on the local network and `mdns::Advertisement` makes yours findable.

A Client connects to a Host, waits for it to accept, sends a note and closes:

```rust,no_run
use tutti_network_midi::{EndpointIdentity, Event};
use tutti_network_midi_udp::NetworkLink;
use tutti_ump::Ump;

let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
let link = NetworkLink::connect("192.168.1.20:5673", identity)?;
// `next_event` never waits; `Builder::notify` wakes a program that would rather not poll.
while !link.next_event().is_some_and(|arrival| matches!(arrival.event, Event::Established { .. })) {
    std::thread::yield_now();
}
// A MIDI 1.0 Note On of middle C.
link.send(&[Ump::masked([0x2090_3C64, 0, 0, 0])])?;
link.close();
# Ok::<(), Box<dyn std::error::Error>>(())
```

[`tutti-network-midi`](https://docs.rs/tutti-network-midi) implements the protocol (Sessions, Invitations, retransmission) without touching the network. This crate connects it to real sockets and runs one thread for each link.

## Platforms

It needs `std` and a network, so it does not build for `wasm32-unknown-unknown`: its socket and mDNS dependencies have no backend for that target. It builds on [`tutti-network-midi`](https://docs.rs/tutti-network-midi), [`tutti-ump`](https://docs.rs/tutti-ump), [`tutti-units`](https://docs.rs/tutti-units) and [`mdns-sd`](https://docs.rs/mdns-sd), and re-exports all four, whose types appear in its API.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
