//! [`FunctionBlockSet`]: a subset of the thirty-two Function Block numbers.

use core::iter::FusedIterator;

use tutti_ump::stream::{FunctionBlockCount, FunctionBlockId};

/// A set of [`FunctionBlockId`]s: 32 bits wide, one for each block number 0 to 31.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FunctionBlockSet(u32);

impl FunctionBlockSet {
    /// No member.
    pub const EMPTY: Self = Self(0);

    /// Adds `block`; whether it was not a member before.
    #[inline]
    pub const fn insert(&mut self, block: FunctionBlockId) -> bool {
        let was = self.contains(block);
        self.0 |= 1 << block.get();
        !was
    }

    /// Removes `block`; whether it was a member.
    #[inline]
    pub const fn remove(&mut self, block: FunctionBlockId) -> bool {
        let was = self.contains(block);
        self.0 &= !(1 << block.get());
        was
    }

    /// Whether `block` is a member.
    #[inline]
    #[must_use]
    pub const fn contains(self, block: FunctionBlockId) -> bool {
        self.0 >> block.get() & 1 != 0
    }

    /// The members, lowest first.
    #[inline]
    pub const fn iter(self) -> FunctionBlockSetIter {
        FunctionBlockSetIter(self.0)
    }

    /// Whether every block numbered below `count` is a member. An Endpoint that
    /// declares `count` blocks numbers them from 0, so this answers whether all of
    /// them are in the set.
    #[must_use]
    pub const fn covers(self, count: FunctionBlockCount) -> bool {
        let n = count.get();
        let below = if n >= 32 { u32::MAX } else { (1u32 << n) - 1 };
        self.0 & below == below
    }
}

/// The members of a [`FunctionBlockSet`], lowest first.
#[derive(Clone, Debug)]
pub struct FunctionBlockSetIter(u32);

impl Iterator for FunctionBlockSetIter {
    type Item = FunctionBlockId;

    fn next(&mut self) -> Option<FunctionBlockId> {
        if self.0 == 0 {
            return None;
        }
        let slot = self.0.trailing_zeros() as u8;
        self.0 &= self.0 - 1;
        FunctionBlockId::new(slot)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.0.count_ones() as usize;
        (n, Some(n))
    }
}

impl DoubleEndedIterator for FunctionBlockSetIter {
    fn next_back(&mut self) -> Option<FunctionBlockId> {
        if self.0 == 0 {
            return None;
        }
        let slot = 31 - self.0.leading_zeros() as u8;
        self.0 &= !(1 << slot);
        FunctionBlockId::new(slot)
    }
}

impl ExactSizeIterator for FunctionBlockSetIter {}
impl FusedIterator for FunctionBlockSetIter {}

impl IntoIterator for &FunctionBlockSet {
    type Item = FunctionBlockId;
    type IntoIter = FunctionBlockSetIter;

    fn into_iter(self) -> FunctionBlockSetIter {
        self.iter()
    }
}

impl IntoIterator for FunctionBlockSet {
    type Item = FunctionBlockId;
    type IntoIter = FunctionBlockSetIter;

    fn into_iter(self) -> FunctionBlockSetIter {
        self.iter()
    }
}

impl FromIterator<FunctionBlockId> for FunctionBlockSet {
    fn from_iter<I: IntoIterator<Item = FunctionBlockId>>(blocks: I) -> Self {
        let mut set = Self::EMPTY;
        set.extend(blocks);
        set
    }
}

impl Extend<FunctionBlockId> for FunctionBlockSet {
    fn extend<I: IntoIterator<Item = FunctionBlockId>>(&mut self, blocks: I) {
        for block in blocks {
            self.insert(block);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_function_block_set_covers_the_blocks_below_a_count() {
        let mut set = FunctionBlockSet::EMPTY;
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
    }

    #[test]
    fn a_function_block_set_has_the_same_set_operations() {
        let id = |raw| FunctionBlockId::new(raw).unwrap();
        let mut set: FunctionBlockSet = [31, 0, 7, 7].map(id).into_iter().collect();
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
}
