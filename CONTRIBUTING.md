# Contributing to tutti-midi

## What belongs here

This repository holds MIDI policy and I/O: the transports that carry the messages the
specifications define (the operating system's ports, a network link, the clock a transport counts
in) and the choices over them. A transport hands an application UMP packets and the time they
arrived, and sends the packets it is given. What to do with a message (which notes to end when a
sender goes away, which device is which) is the application's; which voice a note takes is
`tutti-voice-allocation`'s, in [tutti-midi-effects](https://github.com/tutti-audio/tutti-midi-effects).

It does not hold the specifications' types and state machines (the Universal MIDI Packet, System
Exclusive, MPE, MIDI-CI, Profiles, Property Exchange Resources, MIDI files and the Network MIDI
2.0 wire format), which are in [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec),
or the bindings to each operating system's MIDI API, which are in
[tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform). It has no audio and no
DSP.

| Crate | What it holds |
|---|---|
| `tutti-midi-os` | The operating system's MIDI service as one safe handle, with `Ump` on every platform. It owns the thread each system needs and joins it. |
| `tutti-midi-connection` | Connections to the ports of `tutti-midi-os` that last while a device is unplugged and plugged in again. It owns the thread that opens and closes them. |
| `tutti-midi-time` | The clock and the schedule of `send_at`, used by the two other crates. Builds on the web. |
| `tutti-network-midi-udp` | Network MIDI 2.0 over a UDP socket with its own thread, mDNS, and nonces from the operating system. |

## Checks

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings
cargo test --workspace --locked
cargo test -p tutti-midi-os --features serde --locked
cargo test -p tutti-midi-connection --features serde --locked
cargo test --workspace --all-features --doc --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --document-private-items --locked
cargo deny check
.github/scripts/check-bitwork.sh
.github/scripts/check-prefixes.sh
```

`.github/workflows/ci.yml` also runs the Core MIDI suite on macOS, the web suite under node, the
other targets, docs.rs's build on nightly, the lower bound of each dependency and the list of
files in each package.

The `sequencer-tests` feature needs the kernel's `snd-seq` loaded and `/dev/snd/seq` open to the
user, so CI only lints that suite; run it locally. `services-tests` and `winmm-tests` need a
running Windows MIDI service.

Some cases of `tests/virtual_port` also run over the system's MIDI service, with a copy of the test
program as the other program that uses the port. They make real ports, so they are ignored, and are
run by name on macOS or Linux: `cargo test -p tutti-midi-connection --test virtual_port --
--ignored`.

The Rust examples of the crate READMEs are compiled and run by `cargo test`. The one in the
repository README is a copy of `tutti-midi-os`'s: change both together.

## Dependencies

The crates are built on the specification crates of tutti-midi-spec (`tutti-ump`,
`tutti-network-midi`), on [tutti-units](https://github.com/tutti-audio/tutti-units), on
[tutti-rt](https://github.com/tutti-audio/tutti-rt) (`tutti-rt-lock`, `tutti-rt-main-thread`,
`tutti-rt-metrics`, `tutti-rt-panic`) and, for `tutti-midi-os`, on the bindings of
tutti-midi-platform (`tutti-alsa`, `tutti-core-midi`, `tutti-winmm`, `tutti-midi-services`).
Their types appear in these crates' signatures, so use the same versions.

All are git dependencies pinned by revision, one revision for each repository.

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.

## Releasing

The sibling crates are git dependencies until they are published, and crates.io refuses a crate
with a git dependency, so these crates are published after them. release-plz publishes in
dependency order.
