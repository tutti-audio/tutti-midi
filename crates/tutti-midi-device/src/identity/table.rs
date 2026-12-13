//! [`DeviceTable`]: the MIDI devices connected now, and the events their changes cause.

use std::collections::{BTreeMap, HashMap};

use super::id::{DeviceId, DeviceInfo, OsPortIdentity, PortDirection, PortHandle};

/// A MIDI port as the operating system describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsDevice {
    /// The operating system's handle for the port; a later [`OsChange::Gone`] names the port by it.
    pub handle: PortHandle,
    /// The identity the operating system gives the port; it does not change while the port is
    /// connected.
    pub identity: OsPortIdentity,
    /// The name to show.
    pub name: String,
    /// Which way MIDI flows.
    pub direction: PortDirection,
}

/// A report from a MIDI backend that a port appeared, changed or disappeared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OsChange {
    /// The port is connected with this name and direction. Report it when the port appears, when
    /// you rescan and find it, and when its name or direction changes; repeating an unchanged
    /// report is harmless.
    Present(OsDevice),
    /// The port with this handle was disconnected.
    Gone(PortHandle),
}

/// What an [`OsChange`] did to the [`DeviceTable`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceEvent {
    /// A device was connected that was not listed before.
    Added(DeviceInfo),
    /// A device was disconnected; the value is its last known state.
    Removed(DeviceInfo),
    /// A connected device's name or direction changed; its [`DeviceId`] did not.
    Changed(DeviceInfo),
}

impl DeviceEvent {
    /// Returns the device the event is about.
    #[must_use]
    pub fn info(&self) -> &DeviceInfo {
        let (Self::Added(info) | Self::Removed(info) | Self::Changed(info)) = self;
        info
    }
}

/// How sure the match is when a saved device is looked up in the table
/// ([`DeviceTable::resolve`]).
///
/// Only [`Exact`](Self::Exact) is safe to use without asking the user. How much an identity
/// promises differs: CoreMIDI's unique id names one endpoint and a Product Instance Id names one
/// unit, but an ALSA identity is only a name, so another keyboard of the same model answers to
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// This is the same device; use it. The identity names one unit and exactly one connected
    /// device matches: a CoreMIDI endpoint with the saved unique id, or the port of a Product
    /// Instance Id with the saved name and direction.
    Exact(DeviceInfo),
    /// Exactly one connected device has the saved name, but the identity is only a name (ALSA),
    /// so it could be another unit of the same model. Accept it or ask the user.
    SameName(DeviceInfo),
    /// Several connected devices could be the saved one, or the saved number among identical
    /// devices (above 0) cannot be trusted after a restart. These are the candidates, ordered by
    /// id; let the user choose.
    Ambiguous(Vec<DeviceInfo>),
}

/// How much doubt [`Resolved::bind`] accepts when it picks a device without asking the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BindPolicy {
    /// Accept only an [`Exact`](Resolved::Exact) match, the one that is safe to use unasked.
    ExactOnly,
    /// Accept an exact match, or the only connected device with the saved name
    /// ([`SameName`](Resolved::SameName)), which may be another unit of the same model. For an
    /// application that has no way to ask the user.
    OrSameName,
}

impl Resolved {
    /// Returns the device to use without asking the user, as far as `policy` allows: the exact
    /// match or, under [`BindPolicy::OrSameName`], the one with the same name.
    ///
    /// Returns `None` for everything else. The candidates of an [`Ambiguous`](Self::Ambiguous)
    /// match are for you to ask the user about ([`into_candidates`](Self::into_candidates)).
    #[must_use]
    pub fn bind(self, policy: BindPolicy) -> Option<DeviceInfo> {
        match (self, policy) {
            (Self::Exact(info), _) | (Self::SameName(info), BindPolicy::OrSameName) => Some(info),
            _ => None,
        }
    }

    /// Returns every connected device that could be the saved one, ordered by id: the one device
    /// of an [`Exact`](Self::Exact) or [`SameName`](Self::SameName) match, or the several of an
    /// [`Ambiguous`](Self::Ambiguous) one. List these when you ask the user to choose.
    #[must_use]
    pub fn into_candidates(self) -> Vec<DeviceInfo> {
        match self {
            Self::Exact(info) | Self::SameName(info) => vec![info],
            Self::Ambiguous(candidates) => candidates,
        }
    }
}

/// Whether a device that goes `now` still carries what `saved` used it for.
fn serves(now: PortDirection, saved: PortDirection) -> bool {
    (now.is_input() || !saved.is_input()) && (now.is_output() || !saved.is_output())
}

#[derive(Debug)]
struct Entry {
    handle: PortHandle,
    info: DeviceInfo,
}

/// The MIDI devices that are connected now, by [`DeviceId`].
///
/// Give it each [`OsChange`] your MIDI backend reports with [`apply`](Self::apply); it returns
/// the [`DeviceEvent`] to show the user, or `None` if the report changed nothing. The table does
/// no input or output and holds the operating system's [`PortHandle`] only as an opaque value. A
/// device is reported as `Added` once per connection: its id stays listed until its handle is
/// [`Gone`](OsChange::Gone).
#[derive(Debug, Default)]
pub struct DeviceTable {
    devices: BTreeMap<DeviceId, Entry>,
    by_handle: HashMap<PortHandle, DeviceId>,
}

impl DeviceTable {
    /// Applies `change` and returns the event it causes. A repeat of a known state, and the
    /// departure of an unknown handle, return `None`.
    pub fn apply(&mut self, change: OsChange) -> Option<DeviceEvent> {
        match change {
            OsChange::Present(device) => self.present(device),
            OsChange::Gone(handle) => self.gone(handle),
        }
    }

    fn present(&mut self, device: OsDevice) -> Option<DeviceEvent> {
        if let Some(entry) = self
            .by_handle
            .get(&device.handle)
            .and_then(|id| self.devices.get_mut(id))
        {
            let unchanged =
                entry.info.name == device.name && entry.info.direction == device.direction;
            if unchanged {
                return None;
            }
            entry.info.name = device.name;
            entry.info.direction = device.direction;
            return Some(DeviceEvent::Changed(entry.info.clone()));
        }

        // The first ordinal no listed device holds.
        let id = (0..)
            .map(|ordinal| DeviceId::new(device.identity.clone(), ordinal))
            .find(|id| !self.devices.contains_key(id))?;
        let info = DeviceInfo {
            id: id.clone(),
            name: device.name,
            direction: device.direction,
        };
        self.by_handle.insert(device.handle, id.clone());
        self.devices.insert(
            id,
            Entry {
                handle: device.handle,
                info: info.clone(),
            },
        );
        Some(DeviceEvent::Added(info))
    }

    fn gone(&mut self, handle: PortHandle) -> Option<DeviceEvent> {
        let id = self.by_handle.remove(&handle)?;
        let entry = self.devices.remove(&id)?;
        Some(DeviceEvent::Removed(entry.info))
    }

    /// Returns the connected devices, ordered by id.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &DeviceInfo> + '_ {
        self.devices.values().map(|e| &e.info)
    }

    /// Returns the device with `id`, if it is connected.
    #[must_use]
    pub fn get(&self, id: &DeviceId) -> Option<&DeviceInfo> {
        self.devices.get(id).map(|e| &e.info)
    }

    /// Looks up a device saved in an earlier run among the devices connected now.
    ///
    /// Returns `None` if no connected port has the saved identity; otherwise [`Resolved`] says how
    /// sure the match is. Identical devices are numbered in the order they appear, which can
    /// differ after a restart, so a saved number above 0 is never trusted (see [`DeviceId`]).
    ///
    /// # Matching
    ///
    /// - A CoreMIDI identity names one endpoint: `Exact` when it is present.
    /// - A Product Instance Id names a unit, and all its ports share it, so the
    ///   port is told by its name and direction: `Exact` for the one present
    ///   port with both, `Ambiguous` (the unit's ports) when none or several
    ///   have.
    /// - A WinMM identity with a device interface path, a MIDI Services endpoint id or a
    ///   Web MIDI port id names the device across a replug: `Exact` for the lone
    ///   present device at ordinal 0 that still goes the saved way.
    /// - An ALSA identity, or a WinMM one with no path, is a name alone (the
    ///   client and port name, or the driver's product name and ids): `SameName` for the lone
    ///   present device when the saved ordinal is 0 and it still goes the
    ///   saved way (it cannot be told from another unit of the same name),
    ///   `Ambiguous` for a saved ordinal above 0, several present devices, or
    ///   one that no longer goes the saved way.
    /// - No present device with the identity is `None`.
    #[must_use]
    pub fn resolve(&self, saved: &DeviceInfo) -> Option<Resolved> {
        let identity = saved.id.identity();
        let alike: Vec<DeviceInfo> = self
            .devices
            .range(DeviceId::new(identity.clone(), 0)..)
            .take_while(|(id, _)| id.identity() == identity)
            .map(|(_, entry)| entry.info.clone())
            .collect();
        Some(match (identity, alike.as_slice()) {
            (_, []) => return None,
            (OsPortIdentity::CoreMidi(_), [only]) => Resolved::Exact(only.clone()),
            (OsPortIdentity::Product(_), _) => {
                let port: Vec<DeviceInfo> = alike
                    .iter()
                    .filter(|d| d.name == saved.name && d.direction == saved.direction)
                    .cloned()
                    .collect();
                match port.as_slice() {
                    [only] => Resolved::Exact(only.clone()),
                    [] => Resolved::Ambiguous(alike),
                    _ => Resolved::Ambiguous(port),
                }
            }
            (_, [only]) if saved.id.ordinal() == 0 && serves(only.direction, saved.direction) => {
                if identity.names_a_unit() {
                    Resolved::Exact(only.clone())
                } else {
                    Resolved::SameName(only.clone())
                }
            }
            _ => Resolved::Ambiguous(alike),
        })
    }

    /// Returns the operating system's handle to open `id` by, if it is connected.
    #[must_use]
    pub fn handle(&self, id: &DeviceId) -> Option<PortHandle> {
        self.devices.get(id).map(|e| e.handle)
    }
}

#[cfg(test)]
mod tests;
