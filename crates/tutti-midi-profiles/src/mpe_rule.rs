//! The MPE Profile's rule for the zones enabled together (M2-120 §3.4): they share no Channel.
//! [`MpeProfileRule`] is the [`ProfileRule`] a device asks it with, and [`mpe_zones`] reads the
//! zones a [`ProfileTable`] has enabled.

use tutti_midi_ci::{
    CiDeviceId, ProfileChannels, ProfileId, ProfileRule, ProfileState, ProfileTable,
};
use tutti_midi_mpe::{MpeChannels, MpeZoneSpan};
use tutti_ump::MidiChannel;

use crate::{MpeOverlapError, MpeZoneSet};

/// The MPE Profile zones a [`ProfileTable`] has enabled, and the ones it left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnabledMpeZones {
    /// The zones held together, or `None` with no zone.
    pub zones: Option<MpeZoneSet>,
    /// Each zone left out, as the overlap with the zone held that refused it.
    pub refused: Vec<MpeOverlapError>,
}

/// The zone of the MPE Profile enabled on `manager` for `count` Channels, if it is one: two
/// Channels at least, and the zone ends by Channel 16.
fn zone(manager: MidiChannel, count: ProfileChannels) -> Option<MpeZoneSpan> {
    u8::try_from(count.get())
        .ok()
        .and_then(MpeChannels::new)
        .and_then(|channels| MpeZoneSpan::new(manager, channels))
}

/// The zones of `zones`, in order, held together; one that shares a Channel with the zones held
/// is left out and listed in [`refused`](EnabledMpeZones::refused).
fn held_together(zones: impl IntoIterator<Item = MpeZoneSpan>) -> EnabledMpeZones {
    let mut found = EnabledMpeZones::default();
    for zone in zones {
        found.zones = match found.zones {
            None => Some(MpeZoneSet::single(zone)),
            Some(held) => match held.with(zone) {
                Ok(joined) => Some(joined),
                Err(overlap) => {
                    found.refused.push(overlap);
                    Some(held)
                }
            },
        };
    }
    found
}

/// The zone the MPE Profile has enabled on each Channel address of `table` that has one, lowest
/// Manager first.
fn enabled_zones(table: &ProfileTable) -> impl Iterator<Item = (MidiChannel, MpeZoneSpan)> + '_ {
    table.addresses().filter_map(|address| {
        let CiDeviceId::Channel(manager) = address else {
            return None;
        };
        let entry = table.get(address, ProfileId::MPE)?;
        let count = (entry.state() == ProfileState::Enabled)
            .then(|| entry.channels())
            .flatten()?;
        Some((manager, zone(manager, count)?))
    })
}

/// The zones of the MPE Profile (M2-120) enabled in `table`, lowest Manager first: one per
/// Channel the Profile is enabled on, with the Number of Channels its Enabled Report gave. A
/// Profile enabled without a count (a Version 1 peer sends none), or with one that makes no zone
/// (fewer than two Channels, or past Channel 16), is not a zone, and a zone sharing a Channel with
/// a lower one is left out (section 3.4) and listed in [`refused`](EnabledMpeZones::refused).
///
/// This is the lenient reading, for a caller that follows the zones a peer enabled and skips the
/// rest (a live input). A caller that must refuse a peer whose Profiles make no zone (choosing
/// what to send to a Function Block) wants the strict one.
#[must_use]
pub fn mpe_zones(table: &ProfileTable) -> EnabledMpeZones {
    held_together(enabled_zones(table).map(|(_, zone)| zone))
}

/// The rule that an MPE Profile zone is a zone and shares no Channel with another enabled one
/// (M2-120 §3.4). Any other Profile is admitted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MpeProfileRule;

impl ProfileRule for MpeProfileRule {
    fn admit(
        &self,
        enabled: &ProfileTable,
        address: CiDeviceId,
        profile: ProfileId,
        channels: ProfileChannels,
    ) -> bool {
        let (ProfileId::MPE, CiDeviceId::Channel(manager)) = (profile, address) else {
            return true;
        };
        let Some(candidate) = zone(manager, channels) else {
            return false;
        };
        let mut zones: Vec<_> = enabled_zones(enabled)
            .filter(|(other, _)| *other != manager)
            .collect();
        zones.push((manager, candidate));
        zones.sort_by_key(|(at, _)| at.get());
        // Only a refusal of this manager's zone blocks it.
        !held_together(zones.into_iter().map(|(_, zone)| zone))
            .refused
            .iter()
            .any(|o| o.held.manager() == manager || o.added.manager() == manager)
    }
}

#[cfg(test)]
mod tests;
