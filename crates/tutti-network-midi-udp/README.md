# tutti-network-midi-udp

[![crates.io](https://img.shields.io/crates/v/tutti-network-midi-udp.svg)](https://crates.io/crates/tutti-network-midi-udp)
[![docs.rs](https://docs.rs/tutti-network-midi-udp/badge.svg)](https://docs.rs/tutti-network-midi-udp)
[![license](https://img.shields.io/crates/l/tutti-network-midi-udp.svg)](#license)

Sends and receives Network MIDI 2.0 (M2-124) over UDP.

[`tutti-network-midi`](https://docs.rs/tutti-network-midi) implements the protocol (Sessions, invitations, retransmission) without touching the network. This crate connects it to real sockets.

- `NetworkLink::connect` and `NetworkLink::host` run a `Client` or a `Host` over a UDP socket they bind, at an address as `UdpSocket` takes it: `NetworkLink::connect("192.168.1.20:5673", identity)`, where `identity` is `EndpointIdentity::new("Laptop", "LAPTOP-1")?`. Each returns the link, which starts and owns one thread (named `tutti-network-midi-udp`) that reads the socket and runs the Session timers; `NetworkLink::close` and dropping the link stop it and join it. You send MIDI with `NetworkLink::send`, or at a time of the link's clock with `NetworkLink::send_at`, end Sessions with `NetworkLink::close`, and read what happens with `NetworkLink::next_event`, which never waits; `Builder::notify` sets a hook that says an event may be waiting. A `Host` reports each Invitation as an event you answer with `accept` or `reject`. `Builder` chooses the figures that must be known before the link exists (timers as `Duration`s and counts as plain integers, secrets and users as plain strings, `Builder::secret`, `user`, `admit_all`, `shared_secret` and `users`; all checked when the link is made); `NetworkLink::state`, `remote`, `session_count`, `sessions`, `close_session` and `session_reset` read and end Sessions.
- `Advertisement` and `Browser` publish and find Hosts on the local network by mDNS (DNS-SD, M2-124 section 4).
- `OsNonceSource` supplies a `Host` with random CryptoNonces from the operating system. A CryptoNonce is a one-time value used when a Client authenticates (M2-124, CryptoNonce).

It needs `std` and a network, so it does not build for `wasm32-unknown-unknown`. It builds on [`tutti-network-midi`](https://docs.rs/tutti-network-midi), [`tutti-ump`](https://docs.rs/tutti-ump) and [`tutti-units`](https://docs.rs/tutti-units).

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
