//! The Request IDs one device has in use toward one peer (M2-103 §5.3).

use tutti_midi_set::{MidiSet, MidiSlot};

use super::capabilities::SimultaneousRequests;
use super::chunk::PeRequestId;

impl MidiSlot for PeRequestId {
    type Word = u128;

    fn slot(self) -> u8 {
        self.get()
    }

    fn from_slot(slot: u8) -> Option<Self> {
        Self::new(slot)
    }
}

/// The Request IDs of one peer: a set of the 128 that are in use, and where the
/// next search starts.
#[derive(Clone, Debug, Default)]
pub struct RequestIds {
    used: MidiSet<PeRequestId>,
    next: u8,
}

impl RequestIds {
    const COUNT: u8 = 128;

    /// An ID not in use, searching on from the one after the last given, unless
    /// `limit` IDs are in use already.
    pub fn allocate(&mut self, limit: SimultaneousRequests) -> Option<PeRequestId> {
        if self.used.len() >= usize::from(limit.get()) {
            return None;
        }
        (0..Self::COUNT)
            .filter_map(|step| PeRequestId::new((self.next + step) % Self::COUNT))
            .find(|id| !self.used.contains(*id))
            .inspect(|id| {
                self.used.insert(*id);
                self.next = (id.get() + 1) % Self::COUNT;
            })
    }

    /// Gives `id` back, so it can be allocated again.
    pub fn release(&mut self, id: PeRequestId) {
        self.used.remove(id);
    }
}
