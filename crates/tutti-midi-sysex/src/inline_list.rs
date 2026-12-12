//! A list held inline with a capacity fixed by the type: the storage of the bounded
//! fields of the Universal messages (cue numbers, names, additional information).

use core::fmt;
use core::hash::{Hash, Hasher};

/// Up to `N` items of `T`, held inline: pushing past `N` is refused, never grown.
#[derive(Clone, Copy)]
pub(crate) struct InlineList<T: Copy + Default, const N: usize> {
    items: [T; N],
    len: u8,
}

impl<T: Copy + Default, const N: usize> InlineList<T, N> {
    /// The length is held in a byte.
    const FITS: () = assert!(
        N <= u8::MAX as usize,
        "an InlineList holds at most 255 items"
    );

    /// An empty list.
    pub(crate) fn new() -> Self {
        let () = Self::FITS;
        Self {
            items: [T::default(); N],
            len: 0,
        }
    }

    /// The list of `items`, or `None` for more than `N`.
    pub(crate) fn from_slice(items: &[T]) -> Option<Self> {
        let mut list = Self::new();
        for item in items {
            list.push(*item).then_some(())?;
        }
        Some(list)
    }

    /// Adds `item`; whether there was room.
    pub(crate) fn push(&mut self, item: T) -> bool {
        let Some(slot) = self.items.get_mut(usize::from(self.len)) else {
            return false;
        };
        *slot = item;
        self.len += 1;
        true
    }

    /// The items, in order.
    pub(crate) fn as_slice(&self) -> &[T] {
        &self.items[..usize::from(self.len)]
    }
}

impl<T: Copy + Default, const N: usize> Default for InlineList<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + Default + PartialEq, const N: usize> PartialEq for InlineList<T, N> {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<T: Copy + Default + Eq, const N: usize> Eq for InlineList<T, N> {}

impl<T: Copy + Default + Hash, const N: usize> Hash for InlineList<T, N> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

impl<T: Copy + Default + fmt::Debug, const N: usize> fmt::Debug for InlineList<T, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_slice().fmt(f)
    }
}
