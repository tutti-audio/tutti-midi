#![doc = include_str!("../README.md")]
//! A MIDI backend reports what the operating system says as an [`OsChange`];
//! [`DeviceTable::apply`] returns the [`DeviceEvent`] that change causes, or `None` when it
//! alters nothing.
//!
//! Tracking devices as the operating system reports them:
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
//!
//! A UMP Endpoint describes what a MIDI 2.0 device is and can do
//! ([`tutti_ump::discovery::Endpoint`]). This crate builds the one your application presents
//! ([`bridging::endpoint::local_builder`]), the one a plain MIDI 1.0 device is treated as
//! ([`bridging::endpoint::midi1_device`]) and the one a peer turns out to be from its answers to
//! your discovery requests ([`bridging::endpoint::peer::read`]).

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
