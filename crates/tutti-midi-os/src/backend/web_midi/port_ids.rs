//! The ids this crate gives the ports of an access: stable while the client is open.

use crate::PortDirection;
use crate::PortId;

/// A table from a port's `MIDIPort.id` and direction to the [`PortId`] it is listed under. A port that
/// disappears and comes back (a device unplugged and plugged again, which keeps its `MIDIPort.id`)
/// is listed under the id it had.
#[derive(Debug, Default)]
pub(super) struct PortIds {
    known: Vec<(PortDirection, String)>,
}

impl PortIds {
    /// The id of the port of `direction` whose `MIDIPort.id` is `key`: the one it had, else the next.
    pub(super) fn id_of(&mut self, direction: PortDirection, key: &str) -> PortId {
        let at = self
            .known
            .iter()
            .position(|(known, id)| *known == direction && id == key)
            .unwrap_or_else(|| {
                self.known.push((direction, key.to_owned()));
                self.known.len() - 1
            });
        PortId::from(at as u64)
    }

    /// The `MIDIPort.id` and direction a listed [`PortId`] was given for.
    pub(super) fn key_of(&self, id: PortId) -> Option<&(PortDirection, String)> {
        usize::try_from(u64::from(id))
            .ok()
            .and_then(|at| self.known.get(at))
    }
}

#[cfg(test)]
mod tests;
