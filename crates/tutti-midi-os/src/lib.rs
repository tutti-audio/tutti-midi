//! Talk to the MIDI keyboards, synthesizers and other music devices connected to a computer.
//!
//! *MIDI* is the language these devices speak: "this key went down", "this knob moved". With this
//! crate your program lists the computer's MIDI ports, receives what a keyboard plays and sends
//! notes to a synthesizer. One API covers Linux, macOS, Windows and web browsers.
//!
//! # Quick start
//!
//! Print every note you press on the first MIDI keyboard:
//!
//! ```no_run
//! use std::sync::mpsc;
//! use tutti_midi_os::tutti_ump::Message;
//! use tutti_midi_os::{Builder, Event};
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     // The crate calls this function when there may be something to read.
//!     let (wake, woken) = mpsc::sync_channel(1);
//!     let client = Builder::new()
//!         .notify(move || {
//!             let _ = wake.try_send(());
//!         })
//!         .open()?;
//!
//!     // The ports are listed after `open` returns. `Ready` says the list is complete.
//!     while !std::iter::from_fn(|| client.next_event()).any(|event| event == Event::Ready) {
//!         if let Some(error) = client.error() {
//!             return Err(error.into());
//!         }
//!         woken.recv()?;
//!     }
//!
//!     // An input is a port the computer reads from.
//!     let port = client
//!         .ports()
//!         .into_iter()
//!         .find(|port| port.direction.is_input())
//!         .ok_or("no MIDI input")?;
//!     println!("listening to {}", port.name);
//!     let input = client.open_input(&port)?;
//!
//!     loop {
//!         while let Some(arrival) = input.next_event() {
//!             if let Ok(message) = Message::try_from(arrival.ump)
//!                 && let Some((_channel, note)) = message.started_note()
//!             {
//!                 // 60 is middle C.
//!                 println!("note {} pressed", note.get());
//!             }
//!         }
//!         // Unplugging the keyboard ends the input with an error.
//!         if let Some(error) = input.error() {
//!             return Err(error.into());
//!         }
//!         woken.recv()?;
//!     }
//! }
//! ```
//!
//! On Linux the first input may be the system's "Midi Through" port, which plays nothing by
//! itself. The `monitor` example of the repository takes a port name.
//!
//! # Messages
//!
//! Messages travel as *Universal MIDI Packets* ([`Ump`](tutti_ump::Ump)), the packet format of
//! MIDI 2.0, on every platform. A [`Message`](tutti_ump::Message) is one packet decoded.
//!
//! To build a packet, start from a message:
//!
//! ```
//! use tutti_midi_os::tutti_ump::midi1::channel_voice::{self, NoteNumber};
//! use tutti_midi_os::tutti_ump::midi1::{MidiChannel, U7};
//! use tutti_midi_os::tutti_ump::{Message, Ump};
//!
//! // Middle C, pressed with a velocity (how hard) of 100 out of 127.
//! let note = NoteNumber::new(60).unwrap();
//! let velocity = U7::new(100).unwrap();
//! let pressed = channel_voice::Message::note_on(note, velocity);
//!
//! // `MidiChannel::MIN` is the first channel.
//! let packet = Ump::from(Message::midi1(MidiChannel::MIN, pressed));
//!
//! let decoded = Message::try_from(packet)?;
//! assert_eq!(decoded.started_note().map(|(_, note)| note.get()), Some(60));
//! # Ok::<(), tutti_midi_os::tutti_ump::Unknown>(())
//! ```
//!
//! Send it with [`Output::send`]. The note sounds until you send the matching Note Off.
//!
//! # Which type do you need?
//!
//! **To find devices**, open a [`Client`] and read [`Client::ports`]. An [`Event`] tells you when a
//! [`Port`] appears or disappears.
//!
//! **To receive**, open an [`Input`]. **To send**, open an [`Output`].
//!
//! **To appear as a device** that other applications can connect to, use [`Client::publish`], which
//! gives a [`VirtualEndpoint`].
//!
//! **To change a setting**, such as the name other applications see, use a [`Builder`].
//!
//! **To connect something that is not a system port**, such as a test double, write a backend with
//! the [`custom`] module.
//!
//! # Waiting
//!
//! No call that reads or sends waits for you. [`Builder::notify`] sets a function the crate calls
//! when something may be ready, so your program waits the way it already does.
//!
//! An async program wakes a task from that function. The crate has no async API and depends on no
//! async runtime.
//!
//! # Platform support
//!
//! | Target | Backend | [`Client::publish`] |
//! |---|---|---|
//! | Linux, alsa-lib 1.2.13 or newer at build time | ALSA's UMP sequencer | yes |
//! | macOS 15 and later | Core MIDI | yes |
//! | Windows | Windows MIDI Services and WinMM, chosen at run time | no |
//! | `wasm32-unknown-unknown` | Web MIDI | no |
//!
//! A [`Backend`] is one of these interfaces of the operating system. On every other target
//! [`Client::open`] returns [`Error::Unsupported`], so the same code compiles everywhere.
//!
//! Building on Linux needs `libasound2-dev` and `pkg-config`. With an older alsa-lib the crate
//! still builds, and [`Client::open`] returns [`Error::Unsupported`] with the reason.
//!
//! Windows MIDI Services needs Windows 11 25H2, or the service installed. Where the API is not part
//! of the system, put `Windows.Devices.Midi2.dll` beside the executable (see "The API's DLL" in the
//! docs of `tutti-midi-services`).
//!
//! # Protocols
//!
//! A port speaks MIDI 1.0, MIDI 2.0, or neither yet ([`Port::protocol`]). It refuses the other
//! version's channel messages (M2-104, the UMP specification, sections 3.2 and 3.3.1). This crate
//! never translates between the two; the rules for doing so are in M2-104 Appendix D.
//!
//! WinMM and Web MIDI carry MIDI 1.0 bytes. The crate packs them into packets on Group 1, and back
//! (M2-104 section 6.2). A packet with no byte form is refused with [`Error::NoByteStreamForm`].
//!
//! See [`Output`](Output#what-a-port-takes) for what is refused when you send, and
//! [`Input`](Input#what-arrives) for what is delivered.
//!
//! # Threads
//!
//! You start no thread. Where the system needs one, the client starts it, names it `tutti-midi-os`
//! and ends it when it closes. See [`Client`](Client#threads).
//!
//! # Time
//!
//! Times are [`Instant`](tutti_ump::Instant)s: microseconds since the [`Client`] was opened.
//! Instants of two clients cannot be compared, nor can those of a client and a
//! `tutti-network-midi-udp` link.
//!
//! # Errors
//!
//! One [`Error`] serves the crate, and it converts into a [`std::io::Error`]. When the whole client
//! fails (the service stopped, access was denied), no [`Event`] says so. Read [`Client::error`].
//!
//! # Types from other crates
//!
//! [`tutti_ump`] (packets and messages), [`tutti_midi_time`] (the clock),
//! [`tutti_rt_main_thread`] and [`tutti_units`] (`Losses`, the type of the loss counts) are
//! re-exported. Name their types through this crate and you have
//! the version it was built with.
//!
//! # Crate features
//!
//! - `midi-services` (on by default): the Windows MIDI Services backend.
//! - `winmm`: the WinMM backend of Windows. Both may be on; see [`Backend`].
//! - `serde`: `Serialize` and `Deserialize` on [`PortDirection`], [`OsPortIdentity`] and
//!   [`WinMmPort`].
//! - `test-system`: the module `testing`, a MIDI system for the tests of programs. In a web
//!   browser there is none.
//! - `sequencer-tests`, `services-tests` and `winmm-tests`: test suites that need the kernel's
//!   `snd-seq` or a running Windows MIDI service. Off by default.
//!
//! The two Windows features do nothing on other systems. ALSA, Core MIDI and Web MIDI have no
//! feature: the target selects them.
#![cfg_attr(docsrs, feature(doc_cfg))]
#![cfg_attr(
    all(target_arch = "wasm32", target_os = "unknown"),
    allow(
        clippy::arc_with_non_send_sync,
        reason = "a web backend's handles are not Send or Sync, and nothing on the web shares them across threads"
    )
)]
#![forbid(unsafe_code)]

#[cfg(not(target_has_atomic = "64"))]
compile_error!(
    "tutti-midi-os needs native 64-bit atomics: it counts what its MIDI threads lose. The \
     pure form of MIDI is tutti-midi-spec, whose messages and machines need no atomics."
);

// The README's examples are compiled as tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

mod backend;
mod builder;
mod capabilities;
mod client;
mod core;
pub mod custom;
mod endpoint;
mod error;
mod event;
mod identity;
mod input;
mod input_state;
mod midi1;
mod notify;
mod one_shot;
mod output;
mod output_state;
#[cfg(any(
    all(target_os = "linux", alsa_backend),
    services_backend,
    target_os = "macos",
    web_backend,
    winmm_backend,
    test
))]
mod pairing;
mod port;
#[cfg(any(services_backend, winmm_backend, web_backend, test))]
mod port_ids;
mod port_table;
#[cfg(any(target_os = "macos", test))]
mod process_thread;
mod queue;
mod saved_port;
// What an output scheduled with a system that holds the packets and cannot be asked for them.
mod packet_filter;
#[cfg(any(services_backend, target_os = "macos", test))]
mod scheduled;
mod status;
#[cfg(test)]
mod test_support;
#[cfg(all(
    feature = "test-system",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
#[cfg_attr(docsrs, doc(cfg(feature = "test-system")))]
pub mod testing;
pub mod virtual_endpoint;

pub use backend::Backend;
pub use builder::Builder;
pub use capabilities::Capabilities;
pub use client::Client;
pub use endpoint::VirtualEndpoint;
pub use error::{Error, Unavailable};
pub use event::{Arrival, Event};
pub use identity::{OsPortIdentity, WinMmPort};
pub use input::Input;
pub use output::Output;
pub use port::{Port, PortDirection, PortId};
pub use saved_port::{PortMatch, SavedPort};
/// The crate of [`Clock`](tutti_midi_time::Clock), the clock of a [`Client`], re-exported.
pub use tutti_midi_time;
pub use tutti_rt_main_thread;
pub use tutti_ump;

/// The crate of [`Losses`](tutti_units::Losses), the type of the loss counts, re-exported.
pub use tutti_units;
