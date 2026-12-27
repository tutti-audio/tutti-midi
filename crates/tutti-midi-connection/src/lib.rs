//! Keep MIDI keyboards connected while they are unplugged and plugged in again.
//!
//! The crate `tutti-midi-os` lists the MIDI ports of a computer and opens them. An open port ends
//! when its device is unplugged. A connection from this crate stays: it opens the port again when
//! the device is back, and says when it comes and goes.
//!
//! # Quick start
//!
//! Print every note, from whichever keyboards are plugged in:
//!
//! ```no_run
//! use std::{thread, time::Duration};
//! use tutti_midi_connection::tutti_midi_os::tutti_ump::Message;
//! use tutti_midi_connection::{InputConfig, InputEvent, Ports};
//!
//! let ports = Ports::open()?;
//! let _keyboards = ports.connect_input(InputConfig::default(), |event| match event {
//!     InputEvent::Opened(port) => println!("listening to {}", port.name),
//!     InputEvent::Closed { port, .. } => println!("{} is gone", port.name),
//!     InputEvent::Received { packet, .. } => {
//!         if let Ok(message) = Message::try_from(packet)
//!             && let Some((_address, note)) = message.started_note()
//!         {
//!             println!("note {}", note.get());
//!         }
//!     }
//!     _ => {}
//! });
//! thread::sleep(Duration::from_secs(60));
//! # Ok::<(), tutti_midi_connection::tutti_midi_os::Error>(())
//! ```
//!
//! # One `Ports` for a program
//!
//! [`Ports`] owns the program's link to the MIDI system. Make one and clone it for each part of the
//! program that needs MIDI. On macOS the system allows no second one, and [`Ports::open`] fails
//! with [`Error::ResourceBusy`](tutti_midi_os::Error::ResourceBusy).
//!
//! # Threads
//!
//! A thread of `Ports` named `tutti-midi-connection` opens and closes the ports. It sleeps while
//! there is nothing to do. Messages do not wait for it, not even while a port takes long to open:
//! most come on the thread on which the system delivers them. Only those around the opening and the
//! closing of a port can come on the thread of `Ports`.
//!
//! # Platform support
//!
//! Linux, macOS and Windows, as [`tutti_midi_os`]. In a web browser this crate is empty, since the
//! ports of a browser cannot be used from a thread.
//!
//! # Crate features
//!
//! - `midi-services` (on by default) and `winmm`: the Windows backends, as in `tutti-midi-os`.
//! - `serde`: `Serialize` and `Deserialize` for [`InputConfig`].
#![cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
#![forbid(unsafe_code)]

mod connections;
mod input;
mod ports;

/// Runs the example of the README as a documentation test.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

pub use input::{InputConfig, InputConnection, InputEvent};
pub use ports::Ports;
/// The ports of the system, whose types this crate takes and gives, re-exported.
pub use tutti_midi_os;
/// The clock of [`InputEvent::Received`], re-exported.
pub use web_time;
