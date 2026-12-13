#![doc = include_str!("../README.md")]
//! The pure core of MIDI device detection.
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
//! use tutti_midi_device::{
//!     DeviceEvent, DeviceTable, PortDirection, EndpointId, OsEndpointIdentity, OsChange, OsDevice,
//! };
//!
//! let mut table = DeviceTable::default();
//! let keys = OsDevice {
//!     handle: EndpointId::from_raw(1),
//!     identity: OsEndpointIdentity::alsa("Keystep", "Keystep MIDI 1"),
//!     name: "Keystep: Keystep MIDI 1".into(),
//!     direction: PortDirection::Input,
//! };
//! let Some(DeviceEvent::Added(info)) = table.apply(OsChange::Present(keys.clone())) else {
//!     unreachable!()
//! };
//! assert!(table.list().eq([&info]));
//! // The same report again changes nothing.
//! assert_eq!(table.apply(OsChange::Present(keys)), None);
//! assert!(matches!(
//!     table.apply(OsChange::Gone(EndpointId::from_raw(1))),
//!     Some(DeviceEvent::Removed(_))
//! ));
//! ```

//! The UMP [`Endpoint`](tutti_ump::discovery::Endpoint) is `tutti-ump`'s: what it declares and
//! answers ([`Endpoint::respond`](tutti_ump::discovery::Endpoint::respond)). This crate holds
//! what tutti decides about one ([`local_endpoint`], [`midi1_device`], [`initial_protocol`],
//! [`received_block`]) and [`EndpointDiscovery`], the discoverer's steps over received
//! messages and time as a value (M2-104 §7.1, M2-100 Table 4).
//!
//! ```
//! use std::time::Duration;
//! use web_time::Instant;
//! use tutti_midi_device::{DiscoveryAction, EndpointDiscovery, DiscoveryEnding, STEP_TIMEOUT};
//!
//! let start = Instant::now();
//! let mut out = Vec::new();
//! let mut connection = EndpointDiscovery::new(start, &mut out);
//! // `out` is one `DiscoveryAction::Send(discovery)`. A peer that never answers is sent the
//! // discovery again after each `STEP_TIMEOUT`, and is a MIDI 1.0 device after the third.
//! let first = std::mem::take(&mut out);
//! connection.on_timeout(start + STEP_TIMEOUT, &mut out);
//! assert_eq!(out, first);
//! out.clear();
//! connection.on_timeout(start + 2 * STEP_TIMEOUT, &mut out);
//! out.clear();
//! connection.on_timeout(start + 3 * STEP_TIMEOUT + Duration::from_millis(1), &mut out);
//! assert_eq!(out, [DiscoveryAction::Ended(DiscoveryEnding::Midi1Fallback)]);
//! ```
//!
#![forbid(unsafe_code)]

mod deadline;
mod endpoint;
mod endpoint_discovery;
mod id;
mod inquiry;
mod jr;
mod learned;
mod table;
#[cfg(test)]
mod testing;

pub use endpoint::{
    MidiIdentity, inferred_block, initial_protocol, local_endpoint, midi1_device, received_block,
};
pub use endpoint_discovery::{
    DiscoveryAction, DiscoveryEnding, EndpointDiscovery, MAX_ATTEMPTS, NAME_GRACE, STEP_TIMEOUT,
};
pub use id::{
    DeviceInfo, EndpointId, MidiDeviceId, OsEndpointIdentity, PortDirection, WinMmDevice,
};
pub use inquiry::{INQUIRY_ATTEMPTS, INQUIRY_TIMEOUT, IdentityInquiry, InquiryAction};
pub use jr::{ClockHeard, JrLock, JrReceiver, JrTime, Unmapped};
pub use learned::{Learned, Match, SavedDevice};
pub use table::{BindPolicy, DeviceEvent, DeviceTable, OsChange, OsDevice, Resolved};
