//! The iterator of a collection that holds named values in order.

use core::iter::FusedIterator;
use core::slice;

/// The properties of a collection, in order: each name with its value.
#[derive(Clone, Debug)]
pub struct Pairs<'a, N, V> {
    inner: slice::Iter<'a, (N, V)>,
}

impl<'a, N, V> Pairs<'a, N, V> {
    /// The pairs of `entries`, in order.
    #[must_use]
    pub fn new(entries: &'a [(N, V)]) -> Self {
        Self {
            inner: entries.iter(),
        }
    }
}

impl<'a, N, V> Iterator for Pairs<'a, N, V> {
    type Item = (&'a N, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(n, v)| (n, v))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<N, V> DoubleEndedIterator for Pairs<'_, N, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|(n, v)| (n, v))
    }
}

impl<N, V> ExactSizeIterator for Pairs<'_, N, V> {}

impl<N, V> FusedIterator for Pairs<'_, N, V> {}
