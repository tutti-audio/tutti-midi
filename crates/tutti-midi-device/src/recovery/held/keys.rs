//! [`NoteKeySet`]: a bit per [`NoteKey`], the notes a source holds.

use core::iter::FusedIterator;

use crate::recovery::{ADDRESSES, NoteKey};
use tutti_midi_set::Set;
use tutti_midi1::channel_voice::NoteNumber;

const LANES: usize = ADDRESSES;

/// A set of [`NoteKey`]s stored as one bit per possible key (4 KiB). Iteration is in key order.
///
/// The set is stored inline, so a value this large is best kept in a `Box`.
///
/// ```
/// use tutti_midi_device::recovery::{NoteKeySet, NoteKey};
/// use tutti_ump::Address;
/// use tutti_midi1::MidiChannel;
/// use tutti_midi1::channel_voice::NoteNumber;
/// use tutti_ump::stream::Protocol;
///
/// let mut held = NoteKeySet::new();
/// let key = NoteKey::new(Address::from(MidiChannel::new(0).unwrap()), NoteNumber::new(60).unwrap());
/// assert!(held.insert(key));
/// assert!(!held.insert(key));
/// assert_eq!(held.iter().collect::<Vec<_>>(), [key]);
/// assert!(held.remove(key));
/// assert!(held.is_empty());
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NoteKeySet {
    /// The notes of each Group and Channel, in lane order.
    lanes: [Set<NoteNumber>; LANES],
}

impl Default for NoteKeySet {
    fn default() -> Self {
        Self::new()
    }
}

impl NoteKeySet {
    /// The empty set.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lanes: [Set::EMPTY; LANES],
        }
    }

    /// Adds `key`. Returns `true` if it was not already in the set.
    pub fn insert(&mut self, key: NoteKey) -> bool {
        self.lanes[key.lane()].insert(key.note())
    }

    /// Removes `key`. Returns `true` if it was in the set.
    pub fn remove(&mut self, key: NoteKey) -> bool {
        self.lanes[key.lane()].remove(key.note())
    }

    /// How many keys are in the set: a count of the lanes' bits, 512 words.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lanes.iter().map(|lane| lane.len()).sum()
    }

    /// Whether no key is in the set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lanes.iter().all(|lane| lane.is_empty())
    }

    /// Empties the set.
    pub fn clear(&mut self) {
        self.lanes.fill(Set::EMPTY);
    }

    /// Adds every key of `other`.
    pub fn union_with(&mut self, other: &Self) {
        for (a, b) in self.lanes.iter_mut().zip(&other.lanes) {
            *a |= *b;
        }
    }

    /// The keys, in key order.
    #[must_use]
    pub fn iter(&self) -> NoteKeySetIter<'_> {
        NoteKeySetIter {
            set: self,
            next: self.first(),
            left: self.len(),
        }
    }

    /// The first key, or `None` when the set is empty.
    #[must_use]
    pub fn first(&self) -> Option<NoteKey> {
        self.at_or_after(NoteKey::at(0)?)
    }

    /// Returns the first key after `key`, which need not be in the set. It does not borrow the set
    /// between calls, so you can remove keys while walking.
    #[must_use]
    pub fn next_after(&self, key: NoteKey) -> Option<NoteKey> {
        self.at_or_after(NoteKey::at(key.index() + 1)?)
    }

    /// The first key at `from` or above.
    fn at_or_after(&self, from: NoteKey) -> Option<NoteKey> {
        let first = from.lane();
        if let Some(found) = self.lanes[first].iter_from(from.note()).next() {
            return Some(NoteKey::in_lane(first, found));
        }
        (first + 1..LANES).find_map(|lane| {
            let note = self.lanes[lane].iter().next()?;
            Some(NoteKey::in_lane(lane, note))
        })
    }
}

impl<'a> IntoIterator for &'a NoteKeySet {
    type Item = NoteKey;
    type IntoIter = NoteKeySetIter<'a>;

    fn into_iter(self) -> NoteKeySetIter<'a> {
        self.iter()
    }
}

/// The keys of a [`NoteKeySet`], in key order ([`NoteKeySet::iter`]).
#[derive(Clone, Debug)]
pub struct NoteKeySetIter<'a> {
    set: &'a NoteKeySet,
    next: Option<NoteKey>,
    left: usize,
}

impl Iterator for NoteKeySetIter<'_> {
    type Item = NoteKey;

    fn next(&mut self) -> Option<NoteKey> {
        let key = self.next?;
        self.next = self.set.next_after(key);
        self.left -= 1;
        Some(key)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl ExactSizeIterator for NoteKeySetIter<'_> {}

impl FusedIterator for NoteKeySetIter<'_> {}

#[cfg(test)]
mod tests;
