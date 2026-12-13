//! [`KeyBitset`]: a bit per [`NoteKey`], the notes a source holds.

use core::iter::FusedIterator;

use crate::NoteKey;
use crate::address_index::ADDRESSES;
use tutti_midi_set::MidiSet;
use tutti_ump::NoteNumber;

const LANES: usize = ADDRESSES;

/// A set of [`NoteKey`]s: one bit for each of the 32768 packed keys, 4 KiB, kept in
/// key order. It holds no allocation: a caller that wants it off the stack boxes
/// it.
///
/// ```
/// use tutti_midi_state::{KeyBitset, NoteKey};
/// use tutti_ump::{Address, MidiChannel, NoteNumber, Protocol};
///
/// let mut held = KeyBitset::new();
/// let key = NoteKey::new(Address::from(MidiChannel::new(0).unwrap()), NoteNumber::new(60).unwrap());
/// assert!(held.insert(key));
/// assert!(!held.insert(key));
/// assert_eq!(held.iter().collect::<Vec<_>>(), [key]);
/// assert!(held.remove(key));
/// assert!(held.is_empty());
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyBitset {
    /// The notes of each Group and Channel, in lane order.
    lanes: [MidiSet<NoteNumber>; LANES],
    len: u32,
}

impl Default for KeyBitset {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyBitset {
    /// The empty set.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lanes: [MidiSet::EMPTY; LANES],
            len: 0,
        }
    }

    /// Adds `key`; whether it was not there.
    pub fn insert(&mut self, key: NoteKey) -> bool {
        let added = self.lanes[key.lane()].insert(key.note());
        self.len += u32::from(added);
        added
    }

    /// Removes `key`; whether it was there.
    pub fn remove(&mut self, key: NoteKey) -> bool {
        let removed = self.lanes[key.lane()].remove(key.note());
        self.len -= u32::from(removed);
        removed
    }

    /// How many keys are in the set.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len as usize
    }

    /// Whether no key is in the set.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Empties the set.
    pub fn clear(&mut self) {
        self.lanes.fill(MidiSet::EMPTY);
        self.len = 0;
    }

    /// Adds every key of `other`.
    pub fn union_with(&mut self, other: &Self) {
        for (a, b) in self.lanes.iter_mut().zip(&other.lanes) {
            *a |= *b;
        }
        self.len = self.lanes.iter().map(|lane| lane.len() as u32).sum();
    }

    /// The keys, in key order.
    #[must_use]
    pub fn iter(&self) -> KeyBitsetIter<'_> {
        KeyBitsetIter {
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

    /// The first key after `key`, which need not be in the set: a walk that may remove what
    /// it has passed.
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

impl<'a> IntoIterator for &'a KeyBitset {
    type Item = NoteKey;
    type IntoIter = KeyBitsetIter<'a>;

    fn into_iter(self) -> KeyBitsetIter<'a> {
        self.iter()
    }
}

/// The keys of a [`KeyBitset`], in key order ([`KeyBitset::iter`]).
#[derive(Clone, Debug)]
pub struct KeyBitsetIter<'a> {
    set: &'a KeyBitset,
    next: Option<NoteKey>,
    left: usize,
}

impl Iterator for KeyBitsetIter<'_> {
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

impl ExactSizeIterator for KeyBitsetIter<'_> {}

impl FusedIterator for KeyBitsetIter<'_> {}

#[cfg(test)]
mod tests;
