#![doc = include_str!("../README.md")]
//! This crate holds [`MidiSet`] and [`MidiSlot`] and nothing else: a generic bit set that no MIDI
//! specification defines. `tutti-ump`'s slot types implement [`MidiSlot`] here; a type of another
//! crate (a Request ID, a drum instrument) implements it in its own.
//!
//! A [`MidiSet`] is a set of the members of one small, numbered range (the sixteen channels or
//! groups, the thirty-two Function Blocks, the 128 notes, the 256 Stream IDs), one bit each,
//! over the [`MidiSlot`] its members implement.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

use core::{
    fmt,
    hash::{Hash, Hasher},
    iter::FusedIterator,
    marker::PhantomData,
};

use tutti_ump::{
    MidiChannel, MidiGroup, NoteNumber,
    stream::{FunctionBlockCount, FunctionBlockId},
    sysex::Sysex8StreamId,
};

mod sealed {
    use core::fmt::Debug;
    use core::hash::Hash;

    /// The storage of a set: a fixed number of bits, addressed by slot.
    pub trait Word: Copy + Eq + Hash + Debug {
        /// No bit set.
        const EMPTY: Self;
        /// Every bit set.
        const ALL: Self;
        /// How many bits the word holds.
        const BITS: u32;

        /// Sets the bit of `slot`.
        fn set(&mut self, slot: u8);
        /// Clears the bit of `slot`.
        fn clear(&mut self, slot: u8);
        /// Whether the bit of `slot` is set.
        fn has(&self, slot: u8) -> bool;
        /// How many bits are set.
        fn count(&self) -> u32;
        /// The lowest set slot.
        fn lowest(&self) -> Option<u8>;
        /// The highest set slot.
        fn highest(&self) -> Option<u8>;
        /// The word with the bits below `slot` cleared.
        fn at_or_above(self, slot: u8) -> Self;
        /// The word with the lowest `n` bits set: `n` is at most `BITS`.
        fn below(n: u32) -> Self;
        /// The bits of either word.
        fn or(self, other: Self) -> Self;
        /// The bits of both words.
        fn and(self, other: Self) -> Self;
    }
}

use sealed::Word;

macro_rules! word_of_integer {
    ($($int:ty),*) => {$(
        impl Word for $int {
            const EMPTY: Self = 0;
            const ALL: Self = <$int>::MAX;
            const BITS: u32 = <$int>::BITS;

            fn set(&mut self, slot: u8) {
                *self |= 1 << slot;
            }
            fn clear(&mut self, slot: u8) {
                *self &= !(1 << slot);
            }
            fn has(&self, slot: u8) -> bool {
                *self >> slot & 1 != 0
            }
            fn count(&self) -> u32 {
                self.count_ones()
            }
            fn lowest(&self) -> Option<u8> {
                (*self != 0).then(|| self.trailing_zeros() as u8)
            }
            fn highest(&self) -> Option<u8> {
                (*self != 0).then(|| (<$int>::BITS - 1 - self.leading_zeros()) as u8)
            }
            fn at_or_above(self, slot: u8) -> Self {
                self & (<$int>::MAX << slot)
            }
            fn below(n: u32) -> Self {
                if n >= <$int>::BITS { <$int>::MAX } else { (1 << n) - 1 }
            }
            fn or(self, other: Self) -> Self {
                self | other
            }
            fn and(self, other: Self) -> Self {
                self & other
            }
        }
    )*};
}

word_of_integer!(u16, u32, u64, u128);

/// 256 bits: two `u128`, the low one first.
impl Word for [u128; 2] {
    const EMPTY: Self = [0; 2];
    const ALL: Self = [u128::MAX; 2];
    const BITS: u32 = 256;

    fn set(&mut self, slot: u8) {
        self[usize::from(slot / 128)].set(slot % 128);
    }
    fn clear(&mut self, slot: u8) {
        self[usize::from(slot / 128)].clear(slot % 128);
    }
    fn has(&self, slot: u8) -> bool {
        self[usize::from(slot / 128)].has(slot % 128)
    }
    fn count(&self) -> u32 {
        self[0].count() + self[1].count()
    }
    fn lowest(&self) -> Option<u8> {
        self[0]
            .lowest()
            .or_else(|| self[1].lowest().map(|slot| slot + 128))
    }
    fn highest(&self) -> Option<u8> {
        self[1]
            .highest()
            .map(|slot| slot + 128)
            .or_else(|| self[0].highest())
    }
    fn at_or_above(self, slot: u8) -> Self {
        if slot < 128 {
            [self[0].at_or_above(slot), self[1]]
        } else {
            [0, self[1].at_or_above(slot - 128)]
        }
    }
    fn below(n: u32) -> Self {
        [
            <u128 as Word>::below(n.min(128)),
            <u128 as Word>::below(n.saturating_sub(128)),
        ]
    }
    fn or(self, other: Self) -> Self {
        [self[0] | other[0], self[1] | other[1]]
    }
    fn and(self, other: Self) -> Self {
        [self[0] & other[0], self[1] & other[1]]
    }
}

/// A value that names one slot of a small range: a [`MidiChannel`], a [`MidiGroup`], a
/// [`FunctionBlockId`], a [`NoteNumber`] or a [`Sysex8StreamId`], or a range of an
/// implementor's own. Its `Word` is the storage a [`MidiSet`] of it uses, as wide as the
/// range: `u16`, `u32`, `u64`, `u128` or `[u128; 2]`. [`MidiSet::ALL`] holds every bit of
/// the word, so a range that fills only part of it makes its own `ALL` from its members.
pub trait MidiSlot: Copy {
    /// The bits of a set of this member: 16, 32, 64, 128 or 256.
    type Word: sealed::Word;

    /// The member's slot, from 0, and below the bits of [`Word`](Self::Word): a larger
    /// slot is a bug of the implementor.
    fn slot(self) -> u8;

    /// The member of slot `slot`, or `None` past the range.
    fn from_slot(slot: u8) -> Option<Self>;
}

macro_rules! slot_of {
    ($($ty:ty => $word:ty, $new:expr;)*) => {$(
        impl MidiSlot for $ty {
            type Word = $word;

            fn slot(self) -> u8 {
                self.get()
            }

            fn from_slot(slot: u8) -> Option<Self> {
                $new(slot)
            }
        }
    )*};
}

slot_of! {
    MidiChannel => u16, MidiChannel::new;
    MidiGroup => u16, MidiGroup::new;
    FunctionBlockId => u32, FunctionBlockId::new;
    NoteNumber => u128, NoteNumber::new;
    Sysex8StreamId => [u128; 2], |slot| Some(Sysex8StreamId::new(slot));
}

/// A set of the members of one small range, one bit each: the sixteen [`MidiChannel`]s or
/// [`MidiGroup`]s, the thirty-two [`FunctionBlockId`]s, the 128 [`NoteNumber`]s, the 256
/// [`Sysex8StreamId`]s. It is `Copy`, and holds no allocation.
pub struct MidiSet<T: MidiSlot>(T::Word, PhantomData<T>);

impl<T: MidiSlot> MidiSet<T> {
    /// No member.
    pub const EMPTY: Self = Self(<T::Word as Word>::EMPTY, PhantomData);
    /// Every member of the range.
    pub const ALL: Self = Self(<T::Word as Word>::ALL, PhantomData);

    /// The set whose bit `n` is the member of slot `n`.
    #[must_use]
    pub const fn from_bits(bits: T::Word) -> Self {
        Self(bits, PhantomData)
    }

    /// The bits: bit `n` is the member of slot `n`.
    #[must_use]
    pub const fn bits(self) -> T::Word {
        self.0
    }

    /// Adds `item`; whether it was not a member before.
    #[inline]
    pub fn insert(&mut self, item: T) -> bool {
        let was = self.contains(item);
        self.0.set(item.slot());
        !was
    }

    /// Removes `item`; whether it was a member.
    #[inline]
    pub fn remove(&mut self, item: T) -> bool {
        let was = self.contains(item);
        self.0.clear(item.slot());
        was
    }

    /// Whether `item` is a member.
    #[inline]
    #[must_use]
    pub fn contains(self, item: T) -> bool {
        self.0.has(item.slot())
    }

    /// Whether there is no member.
    #[inline]
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.0 == <T::Word as Word>::EMPTY
    }

    /// How many members there are.
    #[inline]
    #[must_use]
    pub fn len(self) -> usize {
        self.0.count() as usize
    }

    /// Empties the set.
    #[inline]
    pub fn clear(&mut self) {
        self.0 = <T::Word as Word>::EMPTY;
    }

    /// Adds every member of `other`.
    #[inline]
    pub fn union_with(&mut self, other: Self) {
        self.0 = self.0.or(other.0);
    }

    /// The first member at or after `from`, or `None`: a walk that may remove what it has
    /// passed.
    #[inline]
    #[must_use]
    pub fn next_from(self, from: T) -> Option<T> {
        self.0
            .at_or_above(from.slot())
            .lowest()
            .and_then(T::from_slot)
    }

    /// The members, lowest first.
    #[inline]
    pub fn iter(self) -> MidiSetIter<T> {
        MidiSetIter {
            bits: self.0,
            slots: PhantomData,
        }
    }
}

impl MidiSet<FunctionBlockId> {
    /// Whether every block numbered below `count` is a member. An Endpoint that
    /// declares `count` blocks numbers them from 0, so this answers whether all of
    /// them are in the set.
    #[must_use]
    pub fn covers(self, count: FunctionBlockCount) -> bool {
        let below = <u32 as Word>::below(u32::from(count.get()));
        self.0.and(below) == below
    }
}

/// The members of a [`MidiSet`], lowest first.
pub struct MidiSetIter<T: MidiSlot> {
    bits: T::Word,
    slots: PhantomData<T>,
}

impl<T: MidiSlot> Iterator for MidiSetIter<T> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        let slot = self.bits.lowest()?;
        self.bits.clear(slot);
        T::from_slot(slot)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.bits.count() as usize;
        (n, Some(n))
    }
}

impl<T: MidiSlot> DoubleEndedIterator for MidiSetIter<T> {
    fn next_back(&mut self) -> Option<T> {
        let slot = self.bits.highest()?;
        self.bits.clear(slot);
        T::from_slot(slot)
    }
}

impl<T: MidiSlot> ExactSizeIterator for MidiSetIter<T> {}
impl<T: MidiSlot> FusedIterator for MidiSetIter<T> {}

impl<T: MidiSlot> Clone for MidiSetIter<T> {
    fn clone(&self) -> Self {
        Self {
            bits: self.bits,
            slots: PhantomData,
        }
    }
}

impl<T: MidiSlot> fmt::Debug for MidiSetIter<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("MidiSetIter").field(&self.bits).finish()
    }
}

impl<T: MidiSlot> IntoIterator for &MidiSet<T> {
    type Item = T;
    type IntoIter = MidiSetIter<T>;

    fn into_iter(self) -> MidiSetIter<T> {
        self.iter()
    }
}

impl<T: MidiSlot> IntoIterator for MidiSet<T> {
    type Item = T;
    type IntoIter = MidiSetIter<T>;

    fn into_iter(self) -> MidiSetIter<T> {
        self.iter()
    }
}

impl<T: MidiSlot> FromIterator<T> for MidiSet<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        let mut set = Self::EMPTY;
        set.extend(items);
        set
    }
}

impl<T: MidiSlot> Extend<T> for MidiSet<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, items: I) {
        for item in items {
            self.insert(item);
        }
    }
}

impl<T: MidiSlot> Clone for MidiSet<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: MidiSlot> Copy for MidiSet<T> {}

impl<T: MidiSlot> Default for MidiSet<T> {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl<T: MidiSlot> PartialEq for MidiSet<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T: MidiSlot> Eq for MidiSet<T> {}

impl<T: MidiSlot> Hash for MidiSet<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl<T: MidiSlot> fmt::Debug for MidiSet<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("MidiSet").field(&self.0).finish()
    }
}

/// A set is its bits.
#[cfg(feature = "serde")]
impl<T: MidiSlot> serde::Serialize for MidiSet<T>
where
    T::Word: serde::Serialize,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

#[cfg(feature = "serde")]
impl<'de, T: MidiSlot> serde::Deserialize<'de> for MidiSet<T>
where
    T::Word: serde::Deserialize<'de>,
{
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::Word::deserialize(deserializer).map(Self::from_bits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_holds_each_member_once_and_iterates_them_in_order() {
        let mut set = MidiSet::<MidiChannel>::EMPTY;
        assert!(set.is_empty());
        set.insert(MidiChannel::new(0).unwrap());
        set.insert(MidiChannel::new(15).unwrap());
        set.insert(MidiChannel::new(7).unwrap());
        assert!(
            set.iter()
                .eq([0, 7, 15].map(|raw| MidiChannel::new(raw).unwrap()))
        );
        assert!(set.remove(MidiChannel::new(7).unwrap()));
        assert!(!set.remove(MidiChannel::new(7).unwrap()));
        assert!(!set.contains(MidiChannel::new(7).unwrap()));
        assert!(set.contains(MidiChannel::new(15).unwrap()));
        assert_eq!(MidiSet::<MidiChannel>::ALL.iter().count(), 16);
        assert_eq!(MidiSet::<MidiGroup>::ALL.iter().count(), 16);
        let mut groups = MidiSet::<MidiGroup>::EMPTY;
        assert!(groups.insert(MidiGroup::new(3).unwrap()));
        assert!(!groups.insert(MidiGroup::new(3).unwrap()));
        assert_eq!(groups.iter().count(), 1);
    }

    /// A set collects from, extends with and iterates both ways like a
    /// `BTreeSet`, and its iterator knows its length.
    #[test]
    fn a_set_collects_extends_and_iterates_from_either_end() {
        fn channels<const N: usize>(raw: [u8; N]) -> [MidiChannel; N] {
            raw.map(|r| MidiChannel::new(r).unwrap())
        }
        let mut set: MidiSet<MidiChannel> = MidiSet::from_iter(channels([9, 1, 9, 12]));
        set.extend(channels([0]));
        let forward: Vec<_> = (&set).into_iter().map(MidiChannel::get).collect();
        assert_eq!(forward, [0, 1, 9, 12]);
        let backward: Vec<_> = set.iter().rev().map(MidiChannel::get).collect();
        assert_eq!(backward, [12, 9, 1, 0]);
        assert_eq!(set.iter().len(), 4);
        let mut ends = set.iter();
        assert_eq!(ends.next().map(MidiChannel::get), Some(0));
        assert_eq!(ends.next_back().map(MidiChannel::get), Some(12));
        assert_eq!(ends.len(), 2);
    }

    /// A Function Block set covers the blocks numbered below a count.
    #[test]
    fn a_function_block_set_covers_the_blocks_below_a_count() {
        let mut set = MidiSet::<FunctionBlockId>::EMPTY;
        assert!(set.covers(FunctionBlockCount::new(0).unwrap()));
        assert!(!set.covers(FunctionBlockCount::new(1).unwrap()));
        set.insert(FunctionBlockId::new(1).unwrap());
        assert!(!set.covers(FunctionBlockCount::new(2).unwrap()));
        set.insert(FunctionBlockId::new(0).unwrap());
        assert!(set.covers(FunctionBlockCount::new(2).unwrap()));
        assert!(!set.covers(FunctionBlockCount::new(3).unwrap()));
        for id in 0..32 {
            set.insert(FunctionBlockId::new(id).unwrap());
        }
        assert!(set.covers(FunctionBlockCount::MAX));
        assert_eq!(set, MidiSet::ALL);
    }

    /// A Function Block set collects, removes and iterates from either end.
    #[test]
    fn a_function_block_set_has_the_same_set_operations() {
        let id = |raw| FunctionBlockId::new(raw).unwrap();
        let mut set: MidiSet<FunctionBlockId> = [31, 0, 7, 7].map(id).into_iter().collect();
        assert_eq!(
            set.iter().map(FunctionBlockId::get).collect::<Vec<_>>(),
            [0, 7, 31]
        );
        assert_eq!(
            (&set)
                .into_iter()
                .rev()
                .map(FunctionBlockId::get)
                .collect::<Vec<_>>(),
            [31, 7, 0]
        );
        assert!(set.contains(id(7)));
        assert!(set.remove(id(7)));
        assert!(!set.remove(id(7)));
        assert!(set.insert(id(7)));
        assert!(!set.insert(id(7)));
        assert_eq!(set.iter().len(), 3);
    }

    /// A channel set is its bits: bit n is channel n.
    #[test]
    fn a_channel_set_names_the_channels_of_its_bits() {
        let set = MidiSet::<MidiChannel>::from_bits(0b1000_0000_0000_0101);
        let named: Vec<u8> = set.iter().map(MidiChannel::get).collect();
        assert_eq!(named, [0, 2, 15]);
        assert!(set.contains(MidiChannel::new(15).unwrap()));
        assert!(!set.contains(MidiChannel::new(1).unwrap()));
        assert_eq!(set.bits(), 0x8005);
    }

    /// A set over the 128 notes or the 256 Stream IDs holds each across its word
    /// boundary, counts, and finds the first member at or above a slot.
    #[test]
    fn wide_sets_hold_every_slot_of_their_range() {
        let notes: Vec<_> = (0..=127).map(|n| NoteNumber::new(n).unwrap()).collect();
        let mut keys = MidiSet::<NoteNumber>::EMPTY;
        for note in [0, 63, 64, 127] {
            assert!(keys.insert(NoteNumber::new(note).unwrap()));
        }
        assert_eq!(keys.len(), 4);
        assert_eq!(
            keys.iter().map(NoteNumber::get).collect::<Vec<_>>(),
            [0, 63, 64, 127]
        );
        assert_eq!(keys.next_from(notes[1]), Some(notes[63]));
        assert_eq!(keys.next_from(notes[64]), Some(notes[64]));
        assert_eq!(keys.next_from(notes[127]), Some(notes[127]));
        keys.remove(notes[127]);
        assert_eq!(keys.next_from(notes[65]), None);
        assert_eq!(MidiSet::<NoteNumber>::ALL.len(), 128);

        let mut ids = MidiSet::<Sysex8StreamId>::EMPTY;
        for id in [0u8, 127, 128, 255] {
            assert!(ids.insert(Sysex8StreamId::new(id)));
        }
        assert_eq!(
            ids.iter().map(Sysex8StreamId::get).collect::<Vec<_>>(),
            [0, 127, 128, 255]
        );
        assert_eq!(
            ids.iter()
                .rev()
                .map(Sysex8StreamId::get)
                .collect::<Vec<_>>(),
            [255, 128, 127, 0]
        );
        assert_eq!(
            ids.next_from(Sysex8StreamId::new(128)),
            Some(Sysex8StreamId::new(128))
        );
        assert_eq!(MidiSet::<Sysex8StreamId>::ALL.len(), 256);
    }

    /// A range of an implementor's own is a set over a `u64`: 64 slots, the first and
    /// last of them held across the word, and the slot past the range refused.
    #[test]
    fn an_implementors_range_is_a_set_over_its_word() {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        struct Slot64(u8);

        impl MidiSlot for Slot64 {
            type Word = u64;

            fn slot(self) -> u8 {
                self.0
            }

            fn from_slot(slot: u8) -> Option<Self> {
                (slot < 64).then_some(Self(slot))
            }
        }

        let mut set = MidiSet::<Slot64>::EMPTY;
        assert!(set.insert(Slot64(0)));
        assert!(set.insert(Slot64(63)));
        assert_eq!(set.iter().map(|s| s.0).collect::<Vec<_>>(), [0, 63]);
        assert_eq!(MidiSet::<Slot64>::ALL.len(), 64);
        assert_eq!(Slot64::from_slot(64), None);
    }
}
