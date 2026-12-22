//! The WinMM backend, through `tutti-winmm`: MIDI 1.0 bytes, packed into UMP Message Types 0x1,
//! 0x2 and 0x3. Built on Windows with the `winmm` feature.
//!
//! # Thread
//!
//! One thread, named `tutti-midi-os` and at the highest priority the system gives, started when
//! the client opens:
//!
//! - it lists the input and output ports every [`list_interval`](crate::Builder::list_interval)
//!   (winmm tells of no change) and queues what changed;
//! - it owns every output's port, and writes what an output holds to the driver when it is due,
//!   parked between times and sleeping in slices of a millisecond for the last twenty (`pause`),
//!   which std does on a high-resolution timer. A send never waits on the driver, which may
//!   block in `midiOutShortMsg`: the packets are scheduled and the thread writes them;
//! - a System Exclusive message is handed to the driver whole, and the thread asks the driver for
//!   it back every millisecond; the output sends nothing more until it is returned, and ends with a
//!   timeout if the driver keeps it past what its bytes need on a MIDI 1.0 wire plus a second.
//!
//! The driver calls an input's callback on a thread of its own, which fills the input's queue.
//!
//! # Time
//!
//! The driver stamps an input's events with the time since the port started. The stamp is placed
//! on the client's clock by a `PortStart`, which trusts it unless it was seen before it was due or
//! more than a second after. A send carries no stamp: a send at a time is kept by the thread.

mod listing;
mod names;
mod outgoing;
mod pause;
mod port_start;
mod sending;
mod sysex;

#[cfg(winmm_backend)]
mod client;
#[cfg(winmm_backend)]
mod error;
#[cfg(winmm_backend)]
mod input;
#[cfg(winmm_backend)]
mod output;
#[cfg(winmm_backend)]
mod ports;
#[cfg(winmm_backend)]
mod thread;

#[cfg(winmm_backend)]
pub(crate) use client::open;
