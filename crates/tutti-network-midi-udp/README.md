# tutti-network-midi-udp

[![crates.io](https://img.shields.io/crates/v/tutti-network-midi-udp.svg)](https://crates.io/crates/tutti-network-midi-udp)
[![docs.rs](https://docs.rs/tutti-network-midi-udp/badge.svg)](https://docs.rs/tutti-network-midi-udp)
[![license](https://img.shields.io/crates/l/tutti-network-midi-udp.svg)](#license)

Network MIDI 2.0 (M2-124) over UDP: a link that owns its socket thread, mDNS discovery of Hosts, and random nonces from the operating system.

[`tutti-network-midi`](https://docs.rs/tutti-network-midi) implements the protocol (Sessions, invitations, retransmission) without touching the network. This crate connects it to real sockets.

- `NetworkLink::connect` and `NetworkLink::host` run a `Client` or a `Host` over a UDP socket they bind, at an address as `UdpSocket` takes it. `Builder` chooses the figures that must be known before the link exists (timers as `Duration`s, counts as plain integers, secrets and users as plain strings), all checked when the link is made.
- With the link you send MIDI (`send`, or `send_at` at a time of the link's clock), read what happens with `next_event` (an `Arrival`: the event and the time it arrived), which never waits, and end Sessions with `close`. `Builder::notify` sets a hook that says an event may be waiting. A `Host` reports each Invitation as an event you answer with `accept` or `reject`. `state`, `remote`, `session_count`, `sessions`, `close_session` and `session_reset` read and end Sessions.
- `Advertisement` and `Browser` publish and find Hosts on the local network by mDNS (DNS-SD, M2-124 section 4). `Browser` reads the same way as the link: `next_event` and a `notify` hook.
- `OsNonceSource` supplies a `Host` with random CryptoNonces from the operating system. A CryptoNonce is a one-time value used when a Client authenticates (M2-124, CryptoNonce).

## Threads

Each link starts one thread, named `tutti-network-midi-udp`, that reads the socket and runs the Session timers. It asks the operating system for a high priority (best effort) and runs under a panic guard: a panic ends the link as `Error::Panicked`. `close` and dropping the link stop the thread and join it. A `Browser` starts one thread, named `tutti-network-midi-udp-mdns`, joined when it is dropped. The application starts no thread; it polls `next_event` or waits on its `notify` hook.

`NetworkLink`, `Browser`, `Advertisement`, `Builder` and `Error` are `Send` and `Sync`.

## Errors

One type, `Error`, serves the whole crate. It is `Clone`, so `NetworkLink::error` returns the error that ended a link with its source intact, and it converts into `std::io::Error`.

## Platforms

It needs `std` and a network, so it does not build for `wasm32-unknown-unknown`. It builds on [`tutti-network-midi`](https://docs.rs/tutti-network-midi), [`tutti-ump`](https://docs.rs/tutti-ump) and [`tutti-units`](https://docs.rs/tutti-units), and re-exports the first two, whose types its API exposes.

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
