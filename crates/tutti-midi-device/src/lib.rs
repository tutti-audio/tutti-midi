#![doc = include_str!("../README.md")]
//! The sans-IO policy of a MIDI application, one module per concern: [`recovery`] (what to
//! release when a link breaks), [`identity`] (which device is which), [`bridging`] (the UMP
//! Endpoint an application presents and reads, and the MPE mode) and [`clock`] (the JR
//! Timestamps of a sender).
//!
//! A state machine extends the caller's `out` with the actions it takes, none when it has
//! nothing to do; the time it wants to be called again is its `deadline()`.
//!
//! A backend reports what the OS says as an [`OsChange`]; [`DeviceTable::apply`]
//! returns the [`DeviceEvent`] that change causes, or `None` when it alters
//! nothing. The table holds no OS handle, thread or clock, so every transition
//! is a plain test.
//!
//! ```
//! use tutti_midi_device::{DeviceEvent, DeviceTable, OsChange};
//! use tutti_midi_device::identity::{OsDevice, OsPortIdentity, PortDirection, PortHandle};
//!
//! let mut table = DeviceTable::default();
//! let keys = OsDevice {
//!     handle: PortHandle::from(1),
//!     identity: OsPortIdentity::alsa("Keystep", "Keystep MIDI 1"),
//!     name: "Keystep: Keystep MIDI 1".into(),
//!     direction: PortDirection::Input,
//! };
//! let Some(DeviceEvent::Added(info)) = table.apply(OsChange::Present(keys.clone())) else {
//!     unreachable!()
//! };
//! assert!(table.iter().eq([&info]));
//! // The same report again changes nothing.
//! assert_eq!(table.apply(OsChange::Present(keys)), None);
//! assert!(matches!(
//!     table.apply(OsChange::Gone(PortHandle::from(1))),
//!     Some(DeviceEvent::Removed(_))
//! ));
//! ```

//! The UMP [`Endpoint`](tutti_ump::discovery::Endpoint) is `tutti-ump`'s: what it declares and
//! answers ([`Endpoint::respond`](tutti_ump::discovery::Endpoint::respond)), and the
//! [`Initiator`](tutti_ump::discovery::Initiator) that asks a peer what it is. This crate holds
//! what tutti decides about one ([`bridging::endpoint::local_builder`], [`bridging::endpoint::midi1_device`]) and how
//! it reads what an initiator heard ([`bridging::endpoint::peer::read`]).

#![forbid(unsafe_code)]

extern crate alloc;

pub mod identity;

pub mod bridging;
pub mod clock;
mod note_id;
pub mod recovery;
#[cfg(test)]
mod testing;

pub use bridging::MpeMode;
pub use clock::JrReceiver;
pub use identity::{DeviceEvent, DeviceId, DeviceInfo, DeviceTable, OsChange};
pub use note_id::NoteId;
pub use recovery::{Held, HeldControllers, NoteKey};
