//! A set of MPE Profile zones that share no channel (M2-120 §3.4).

use tutti_midi_mpe::MpeZoneSpan;
use tutti_ump::MidiChannel;

/// Two zones of a [`MpeZoneSet`] that share a channel (M2-120 §3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the MPE zones of channels {} and {} overlap", .held.manager().get(), .added.manager().get())]
pub struct MpeOverlapError {
    /// The zone already in the set.
    pub held: MpeZoneSpan,
    /// The zone that was added.
    pub added: MpeZoneSpan,
}

/// The MPE Profile zones of one Group: at least one, in order of Manager
/// Channel, no two sharing a channel (M2-120 §3.4). Sixteen channels hold at
/// most [`MAX`](Self::MAX) zones of two.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MpeZoneSet {
    zones: [Option<MpeZoneSpan>; Self::MAX],
}

impl MpeZoneSet {
    /// The most zones: eight, each with two channels at least.
    pub const MAX: usize = 8;

    /// The set of `zone` alone.
    #[must_use]
    pub const fn single(zone: MpeZoneSpan) -> Self {
        let mut zones = [None; Self::MAX];
        zones[0] = Some(zone);
        Self { zones }
    }

    /// The set with `zone` added.
    ///
    /// # Errors
    ///
    /// [`MpeOverlapError`] when `zone` shares a channel with a zone held, which
    /// every ninth zone does.
    pub fn with(self, zone: MpeZoneSpan) -> Result<Self, MpeOverlapError> {
        if let Some(held) = self.zones().find(|held| held.overlaps(zone)) {
            return Err(MpeOverlapError { held, added: zone });
        }
        let mut zones = [None; Self::MAX];
        let mut count = 0;
        // The zones share no channel and each has two, so at most 7 are held here.
        for z in self.zones().chain([zone]) {
            zones[count] = Some(z);
            count += 1;
        }
        zones[..count].sort_unstable_by_key(|z| z.map(|z| z.manager().get()));
        Ok(Self { zones })
    }

    /// The zones, lowest Manager Channel first.
    pub fn zones(&self) -> impl Iterator<Item = MpeZoneSpan> + Clone + '_ {
        self.zones.iter().copied().flatten()
    }

    /// The zone that has `channel`, as its Manager or as a Member.
    #[must_use]
    pub fn zone_of(&self, channel: MidiChannel) -> Option<MpeZoneSpan> {
        self.zones().find(|z| z.contains(channel))
    }
}
