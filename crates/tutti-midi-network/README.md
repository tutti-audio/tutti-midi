# tutti-midi-network

[![crates.io](https://img.shields.io/crates/v/tutti-midi-network.svg)](https://crates.io/crates/tutti-midi-network)
[![docs.rs](https://docs.rs/tutti-midi-network/badge.svg)](https://docs.rs/tutti-midi-network)
[![license](https://img.shields.io/crates/l/tutti-midi-network.svg)](#license)

This crate carries MIDI 2.0 over a local network: Universal MIDI Packets in UDP datagrams between a Client and a Host, with the Session that connects them and the discovery that finds a Host.

It reads and writes the wire format and runs both ends of a Session as state machines that own no socket, no clock and no source of random bytes (a Host takes a `NonceSource`), and it names the DNS-SD service type and TXT keys a Host is published under. Running one over a UDP socket, publishing and browsing Hosts by mDNS and the operating system's random nonces are [`tutti-midi-network-udp`](https://docs.rs/tutti-midi-network-udp)'s. It builds on [`tutti-ump`](https://docs.rs/tutti-ump) and [`tutti-units`](https://docs.rs/tutti-units), so you can use it on its own.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
