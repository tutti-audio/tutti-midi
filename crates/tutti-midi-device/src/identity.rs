//! Keeps a list of the MIDI ports the operating system reports, gives each a stable [`DeviceId`],
//! and matches a device you saved in an earlier run against the ports present now.
//!
//! Start with [`DeviceTable`].
//!
//! # Examples
//!
//! Save a device, restart with a fresh table and find the device again:
//!
//! ```
//! use tutti_midi_device::identity::{
//!     BindPolicy, OsDevice, OsPortIdentity, PortDirection, PortHandle, Resolved,
//! };
//! use tutti_midi_device::{DeviceEvent, DeviceTable, OsChange};
//!
//! let device = |handle| OsDevice {
//!     handle: PortHandle::from(handle),
//!     identity: OsPortIdentity::alsa("Keystep", "Keystep MIDI 1"),
//!     name: "Keystep: Keystep MIDI 1".into(),
//!     direction: PortDirection::Input,
//! };
//!
//! // First run: the device appears and the application saves its `DeviceInfo`.
//! let mut table = DeviceTable::default();
//! let Some(DeviceEvent::Added(saved)) = table.apply(OsChange::Present(device(1))) else {
//!     unreachable!()
//! };
//!
//! // Next run: the same port appears under another handle.
//! let mut table = DeviceTable::default();
//! table.apply(OsChange::Present(device(7)));
//! let resolved = table.resolve(&saved).unwrap();
//! // ALSA names ports by name only, so this is the same name, not proof of the same unit.
//! assert!(matches!(resolved, Resolved::SameName(_)));
//! let found = resolved.bind(BindPolicy::OrSameName).unwrap();
//! assert_eq!(table.handle(&found.id), Some(PortHandle::from(7)));
//! ```

mod id;
mod learned;
mod table;

pub use id::{DeviceId, DeviceInfo, OsPortIdentity, PortDirection, PortHandle, WinMmPort};
pub use learned::{Learned, Match, SavedDevice};
pub use table::{BindPolicy, DeviceEvent, DeviceTable, OsChange, OsDevice, Resolved};
