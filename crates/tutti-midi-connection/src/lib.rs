//! Keep MIDI keyboards and synthesizers connected while they are unplugged and plugged in again.
//!
//! The crate `tutti-midi-os` lists the MIDI ports of a computer and opens them. An open port ends
//! when its device is unplugged. A connection from this crate stays: it opens the port again when
//! the device is back, and says when it comes and goes. A connection to one named port also says
//! that it is missing.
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
//! # Inputs and outputs
//!
//! **To receive**, from one keyboard or from all of them, use
//! [`Ports::connect_input`] with an [`InputConfig`].
//!
//! **To send** to one synthesizer or other device, use [`Ports::connect_output`] with an
//! [`OutputConfig`].
//!
//! For example, play what comes from any keyboard on a synthesizer that the user has chosen:
//!
//! ```no_run
//! use tutti_midi_connection::tutti_midi_os::SavedPort;
//! use tutti_midi_connection::{InputConfig, InputEvent, OutputConfig, Ports};
//!
//! # fn play_through(ports: &Ports, saved: SavedPort) {
//! let synth = ports.connect_output(OutputConfig::port(saved), |event| println!("{event:?}"));
//! let _keyboards = ports.connect_input(InputConfig::default(), move |event| {
//!     if let InputEvent::Received { packet, at, .. } = event {
//!         // While the synthesizer is unplugged, what is played is dropped.
//!         let _ = synth.send_at(at, &[packet]);
//!     }
//! });
//! # std::thread::park();
//! # }
//! ```
//!
//! # A port of the program
//!
//! [`Ports::publish`] makes a port that other programs see and connect to, which receives and
//! sends: see [`VirtualPort`]. Linux and macOS have them; Windows and web pages answer
//! [`Error::Unsupported`](tutti_midi_os::Error::Unsupported).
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
//! there is nothing to do.
//!
//! Received messages do not wait for it, not even while a port takes long to open. Most come on the
//! thread on which the system delivers them. Only those around the opening and the closing of a
//! port can come on the thread of `Ports`.
//!
//! [`OutputConnection::send_at`] sends on the thread that calls it. Closing an output waits for its
//! scheduled packets, and other ports are opened and closed after that.
//!
//! # Platform support
//!
//! Linux, macOS, Windows and web pages, as [`tutti_midi_os`].
//!
//! In a web page the same program works, with a timer of the page in place of the thread; a page
//! whose timers are slowed opens ports later, and still receives. The browser asks the user for
//! access, and a refusal is
//! [`Error::PermissionDenied`](tutti_midi_os::Error::PermissionDenied). Nothing can block there, so
//! [`PortsReady`] is only awaited, the functions of connections need not be `Send`, and a panic in
//! one ends the program.
//!
//! # Crate features
//!
//! - `midi-services` (on by default) and `winmm`: the Windows backends, as in `tutti-midi-os`.
//! - `serde`: `Serialize` and `Deserialize` for [`InputConfig`] and [`OutputConfig`].
#![forbid(unsafe_code)]

mod connections;
mod input;
mod output;
mod page_local;
mod ports;
mod ready;
mod state;
mod virtual_port;
#[cfg(all(test, target_arch = "wasm32", target_os = "unknown"))]
mod web_tests;

/// Runs the example of the README as a documentation test.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

pub use input::{InputConfig, InputConnection, InputEvent};
pub use output::{OutputConfig, OutputConnection, OutputEvent};
pub use ports::Ports;
pub use ready::PortsReady;
pub use state::ConnectionState;
pub use virtual_port::{VirtualPort, VirtualPortEvent, VirtualPortSender};

// What a program shares between threads it can share in a web page too.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Ports>();
    assert_send_sync::<InputConnection>();
    assert_send_sync::<OutputConnection>();
    assert_send_sync::<PortsReady>();
    assert_send_sync::<VirtualPortSender>();
};
/// The ports of the system, whose types this crate takes and gives, re-exported.
pub use tutti_midi_os;
/// The notifier that [`Ports::add_change_notifier`] takes, re-exported.
pub use tutti_rt_notify;
/// The clock of [`InputEvent::Received`], re-exported.
pub use web_time;
