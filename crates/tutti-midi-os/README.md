# tutti-midi-os

[![crates.io](https://img.shields.io/crates/v/tutti-midi-os.svg)](https://crates.io/crates/tutti-midi-os)
[![docs.rs](https://docs.rs/tutti-midi-os/badge.svg)](https://docs.rs/tutti-midi-os)
[![license](https://img.shields.io/crates/l/tutti-midi-os.svg)](#license)

The operating system's MIDI service as one safe handle: list the ports, open one for input or output, and publish a virtual UMP Endpoint, with `Ump` on every platform.

**This release: ALSA on Linux, Core MIDI on macOS, Windows MIDI Services and WinMM on Windows, and Web MIDI in the browser (`wasm32-unknown-unknown`).** On every other target `Client::open` ends with `Error::Unsupported`, so the one public surface compiles everywhere. Linux needs alsa-lib 1.2.13 or newer when the crate is built (`libasound2-dev` and `pkg-config`); without it the crate still builds, and `Client::open` ends with `Error::Unsupported`, naming the reason. The settings only the backends to come read have no effect yet, and their documentation says so.

On Windows both backends are cargo features: `midi-services` (on by default) and `winmm`. Both may be on, and the application chooses at run time with `Builder::backend` among `Backend::available()`, the services this build compiled (`Backend::Alsa` on Linux, `Backend::CoreMidi` on macOS, `Backend::WebMidi` on the web, `Backend::MidiServices` and `Backend::WinMm` on Windows); without a choice the first is used, Windows MIDI Services if it is compiled in, else WinMM. A backend this build did not compile is refused by name (`Error::Unsupported`), and there is no silent fallback: when Windows MIDI Services is missing or stopped, the client ends with `Error::Unavailable` (`Client::error`) and the application may open WinMM instead. Windows MIDI Services starts the service, if it is stopped, on a thread the client owns, so `open` returns at once and `Event::Ready` follows (`Builder::start_timeout` bounds it). Windows MIDI Services needs Windows 11 25H2 or a machine with the service installed, and `Windows.Devices.Midi2.dll` beside the executable where the API is not in the box (see the `tutti-midi-services` docs, "The API's DLL").

- `Client::open` (or `Builder` for the settings) returns the handle. It lists the ports the system offers (`Client::ports`), reports ports that appear or vanish (`Client::next_event`: `Event::Present`, `Event::Gone`, and `Event::Ready` when the first listing is complete), and opens them: `Client::open_input` gives an `Input` whose `next_event` returns each `Arrival` (the packet and the time it arrived), `Client::open_output` an `Output` that sends now (`send`) or at a time of the client's clock (`send_at`), and `Client::publish` a `VirtualEndpoint`, a virtual Endpoint other applications see. The endpoint stays on the main thread; its `sender()` and `receiver()` are `Send` and carry the packets across threads.
- It owns the thread each system needs and starts none for the application: ALSA's poll loop, Core MIDI's run loop, WinMM's list and timed sends. The thread is named `tutti-midi-os`, asks for high priority where it reads input, and is joined by `Client::close` and when the last of the client and its handles drops. Nothing about it is in the API. `next_event` never waits, and `Builder::notify` sets a hook that says something may be waiting.
- It takes backends of your own. The operating system's backends and an outside one are the same kind of thing, an implementation of the traits of the `custom` module (`ClientInterface`, `InputInterface`, `OutputInterface`), and `Builder::custom` plugs one in: the crate keeps the list of ports and its events, the queues and what they lose, the hook, and closing for it. `Client::as_custom` gives the backend back as its own type, `Client::backend` is `None` for it, and `Client::capabilities` tells what a backend can do. The module's documentation has a complete example.
- It speaks UMP. ALSA, Core MIDI and Windows MIDI Services are UMP native; WinMM and Web MIDI speak MIDI 1.0 bytes, which the crate packs into UMP Message Types 0x1, 0x2 and 0x3 and back. It never translates MIDI 2.0 to or from MIDI 1.0 (M2-104 Appendix D). A `Port` says what the system reports of its UMP Endpoint, as the specification has it: `Port::protocols` is the protocols the Endpoint supports (Endpoint Info, section 7.1.2) and `Port::protocol` the one in use (Stream Configuration, section 7.1.6), `None` while none is agreed (Windows MIDI Services before negotiation); no backend reports what the system did not. The rule is the same everywhere, by `tutti_ump::stream::Protocol::uses` (M2-104 sections 3.2, 3.2.1 and 3.3.1): on a port in MIDI 1.0 (`Some(Protocol::Midi1)`) a Type 0x4 packet sent is refused by name (`Error::NotInProtocol`) and one received is counted lost (`Input::losses`), and on a port in MIDI 2.0 the same holds for Type 0x2; on a port whose protocol is `None` nothing is refused or dropped. WinMM and Web MIDI, whose wire is a byte stream, also refuse what has no bytes there (section 6.2, `Error::NoByteStreamForm`).
- It does not decide what a port is for. Which device is which across restarts (`Port::identity`), recovery of held notes, MIDI-CI and negotiation are the application's, or the specification crates'.

| Target | Backend | Publish | Release |
|---|---|---|---|
| Linux (alsa-lib 1.2.13 or newer, at build time) | ALSA's UMP sequencer | yes | this one |
| macOS | Core MIDI | macOS 15 and later | this one |
| Windows | Windows MIDI Services and WinMM, chosen at run time | no | this one |
| `wasm32-unknown-unknown` | Web MIDI | no | this one |

It builds on the specification crates of [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec) (`tutti-ump`), on [tutti-rt](https://github.com/tutti-audio/tutti-rt) and on the bindings of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform), and re-exports `tutti_ump` and `tutti_rt_main_thread`, whose types its API exposes.

**What Web MIDI has been checked with.** In headless Chrome 154 (`tests/web_browser`, run by `wasm-bindgen-test-runner` with a chromedriver and a profile that grants `midi` and `midi_sysex`; see the test's header for the command), against the ALSA `Midi Through` pair Chrome lists on Linux: the granted access and `Ready`, the listing and its facts, the capabilities, `open_input` and `open_output`, `send` and `send_at` (order of the times), System Exclusive with and without the access's `sysex`, the removal of a listener and the closing of a port, watched through the calls the crate makes to the browser and the `connection` the ports end in (including the opens and closes that overlap). The refusal and missing-API paths of `open` run under node (`tests/web`, in CI). Not checked: the relist on `statechange` (no device is plugged or unplugged), a refusal by the user in a real browser (a stand-in rejects under node), an output whose port goes away, Firefox and Safari, and `Client::publish` (a `MainThreadMarker` cannot be made on `wasm32-unknown-unknown`, so the call cannot be written there). The browser tests are not in CI: they need a chromedriver and ALSA's `snd-seq`.

## Examples

The crate starts the thread the system needs and owns it; `next_event` never waits, and `Builder::notify` sets a hook the thread calls when something may be waiting. The hook must not block: it only signals. So a program waits in the way it already waits.

A blocking start-up and receive loop: the hook, which may run on any thread, signals an `mpsc` channel, the program waits for `Event::Ready` (or for the client to end), opens the first input and reads it until it ends.

```rust,no_run
use std::sync::mpsc;
use tutti_midi_os::{Builder, Event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // One place for a wake-up: a signal sent while the program is busy waits for it.
    let (wake, woken) = mpsc::sync_channel(1);
    let client = Builder::new()
        // Called on whichever thread delivered, so it only signals.
        .notify(move || {
            let _ = wake.try_send(());
        })
        .open()?;

    // The first listing is complete at `Ready`; the client may end before it.
    'start: loop {
        while let Some(event) = client.next_event() {
            if matches!(event, Event::Ready) {
                break 'start;
            }
        }
        if let Some(error) = client.error() {
            return Err(error.into());
        }
        woken.recv()?;
    }

    let port = client
        .ports()
        .into_iter()
        .find(|port| port.direction.is_input())
        .ok_or("no input port")?;
    let input = client.open_input(&port)?;
    loop {
        while let Some(arrival) = input.next_event() {
            println!("{:08x?} at {} us", arrival.ump.words(), arrival.at.as_micros());
        }
        if let Some(error) = input.error() {
            return Err(error.into());
        }
        if input.is_closed() {
            return Ok(());
        }
        woken.recv()?;
    }
}
```

An async start-up and receive loop is the same, with the hook waking a task: the hook calls `tokio::sync::Notify::notify_one`, which keeps a wake-up for a task that is not waiting yet, and the task reads `next_event` until it is `None`, then `.notified().await`. The crate has no async API and no dependency on an executor, and this snippet is not compiled with the crate: `tokio` is not a dependency of it, not even a dev-dependency, so no executor is built when the crate is.

```rust,ignore
use std::sync::Arc;
use tutti_midi_os::{Builder, Event};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let wake = Arc::new(tokio::sync::Notify::new());
    let client = Builder::new()
        // Called on whichever thread delivered (the crate's, the system's or a caller's):
        // `notify_one` never blocks.
        .notify({
            let wake = Arc::clone(&wake);
            move || wake.notify_one()
        })
        .open()?;

    'start: loop {
        while let Some(event) = client.next_event() {
            if matches!(event, Event::Ready) {
                break 'start;
            }
        }
        if let Some(error) = client.error() {
            return Err(error.into());
        }
        wake.notified().await;
    }

    let port = client
        .ports()
        .into_iter()
        .find(|port| port.direction.is_input())
        .ok_or("no input port")?;
    let input = client.open_input(&port)?;
    loop {
        while let Some(arrival) = input.next_event() {
            println!("{:08x?} at {} us", arrival.ump.words(), arrival.at.as_micros());
        }
        if let Some(error) = input.error() {
            return Err(error.into());
        }
        if input.is_closed() {
            return Ok(());
        }
        wake.notified().await;
    }
}
```

Part of [tutti-midi](https://github.com/tutti-audio/tutti-midi): MIDI 2.0 crates for Rust.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
