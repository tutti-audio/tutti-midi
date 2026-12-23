//! [`PortIds`]: the ids of the ports of a backend whose operating system gives none, and the keys of
//! devices that look alike.

use std::collections::BTreeMap;

use crate::PortId;

/// Ids for the ports of a backend whose operating system gives none: a counter, never reused
/// in the process.
#[cfg(any(services_backend, winmm_backend, web_backend, test))]
#[derive(Debug)]
pub(crate) struct PortIds<K: Ord> {
    next: u64,
    ids: BTreeMap<K, PortId>,
}

#[cfg(any(services_backend, winmm_backend, web_backend, test))]
impl<K: Ord> PortIds<K> {
    pub(crate) fn new() -> Self {
        Self {
            next: 0,
            ids: BTreeMap::new(),
        }
    }

    /// The id `key` has, if it ever had one.
    #[cfg(any(services_backend, test))]
    pub(crate) fn get(&self, key: &K) -> Option<PortId> {
        self.ids.get(key).copied()
    }

    /// The key an id was given for, if it was given one.
    #[cfg(any(web_backend, test))]
    pub(crate) fn key_of(&self, id: PortId) -> Option<&K> {
        self.ids
            .iter()
            .find_map(|(key, given)| (*given == id).then_some(key))
    }

    /// The id of the port `key` names: the one it had, or a new one. A key that disappears and
    /// comes back keeps its id, and no id is given to two keys.
    pub(crate) fn id_for(&mut self, key: K) -> PortId {
        let next = &mut self.next;
        *self.ids.entry(key).or_insert_with(|| {
            let handle = PortId::from(*next);
            *next += 1;
            handle
        })
    }
}

/// Each key with its occurrence: the position among the keys before it that are equal to it. Two
/// identical devices have the keys `(key, 0)` and `(key, 1)`, so a list that shifts when another
/// device goes keeps each device's key.
#[cfg(any(winmm_backend, test))]
pub(crate) fn with_occurrences<K: Ord + Clone>(keys: &[K]) -> Vec<(K, usize)> {
    let mut seen: BTreeMap<K, usize> = BTreeMap::new();
    keys.iter()
        .map(|key| {
            let occurrence = seen.entry(key.clone()).or_insert(0);
            let at = *occurrence;
            *occurrence += 1;
            (key.clone(), at)
        })
        .collect()
}

#[cfg(test)]
mod tests;
