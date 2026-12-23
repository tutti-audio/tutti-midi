//! The ports winmm lists, as this crate's [`Port`]s.
//!
//! winmm numbers ports by position in a list that shifts when a device comes or goes, so a port's
//! handle is minted for what names its device and which of the ports with that name it is, and
//! never read from the position.

use super::names::{PortNames, distinct};
use crate::port_ids::{PortIds, with_occurrences};
use crate::{OsPortIdentity, Port, PortDirection, WinMmPort};
use tutti_ump::discovery::Protocols;
use tutti_ump::stream::Protocol;

/// What winmm reports of one listed port.
#[derive(Clone, Debug)]
pub(super) struct Reported {
    /// What names the port's device across a replug.
    pub(super) device: WinMmPort,
    /// The friendly name, or the driver's where the device has none.
    pub(super) name: String,
    /// The driver's name for the port.
    pub(super) driver_name: String,
}

/// The ids minted for WinMM's ports: one per identity and occurrence, never reused.
pub(super) type WinMmIds = PortIds<(OsPortIdentity, usize)>;

/// The ports of one `direction` (`Input` or `Output`), in list order, as the client lists them.
///
/// A port's identity is its device's, for its direction. Ports with the same identity are told
/// apart by their order among them, so a list that shifts when another device goes keeps each
/// device's handle. Every port is MIDI 1.0 with no Endpoint of its own.
pub(super) fn ports(
    direction: PortDirection,
    ids: &mut WinMmIds,
    listed: &[Reported],
) -> Vec<Port> {
    let identities: Vec<OsPortIdentity> = listed
        .iter()
        .map(|port| match direction {
            PortDirection::Input => OsPortIdentity::winmm_input(port.device.clone()),
            _ => OsPortIdentity::winmm_output(port.device.clone()),
        })
        .collect();
    let shown: Vec<PortNames<'_>> = listed
        .iter()
        .map(|port| PortNames {
            name: &port.name,
            driver_name: &port.driver_name,
        })
        .collect();
    let names = distinct(&shown);
    with_occurrences(&identities)
        .into_iter()
        .zip(names)
        .map(|((identity, occurrence), name)| Port {
            id: ids.id_for((identity.clone(), occurrence)),
            identity,
            name,
            direction,
            protocols: Some(Protocols::Midi1),
            protocol: Some(Protocol::Midi1),
            endpoint: None,
        })
        .collect()
}

#[cfg(test)]
mod tests;
