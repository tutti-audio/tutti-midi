//! The client's kept list of ports, and the events that keep a reader of the list up to date.

use std::collections::BTreeMap;

use crate::{Event, Port, PortHandle};

/// The list of ports as the events have reported it so far.
///
/// A backend looks at the operating system, then gives [`update`](Self::update) the whole list it
/// saw; the table updates itself and returns the events that tell a reader what changed. The
/// caller queues the events after the update, so [`ports`](Self::ports) and the events are one
/// reading.
#[derive(Debug, Default)]
pub(crate) struct PortTable {
    kept: BTreeMap<PortHandle, Port>,
    ready: bool,
}

impl PortTable {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Makes `present`, the whole list of one look, the kept list, and returns the events:
    ///
    /// - `Gone` for each kept port that is not in `present`, whose identity is another in
    ///   `present` (the operating system gave its handle to another device), or that `departed`
    ///   names (a new occupant the operating system's announcements told of, though the look
    ///   shows an identical one). A handle is never reported under another identity without this
    ///   pair.
    /// - Then `Present` for each port of `present` that is new, was reported `Gone` above, or
    ///   differs from the kept one in its name, direction, protocol or endpoint. A port that is
    ///   unchanged reports nothing.
    pub(crate) fn update(
        &mut self,
        present: Vec<Port>,
        departed: impl Fn(PortHandle) -> bool,
    ) -> Vec<Event> {
        let now: BTreeMap<PortHandle, Port> = present
            .into_iter()
            .map(|port| (port.handle, port))
            .collect();
        let replaced = |handle: &PortHandle, kept: &Port| {
            now.get(handle)
                .is_none_or(|port| port.identity != kept.identity)
                || departed(*handle)
        };
        let mut events: Vec<Event> = self
            .kept
            .iter()
            .filter(|(handle, kept)| replaced(handle, kept))
            .map(|(handle, _)| Event::Gone(*handle))
            .collect();
        for (handle, port) in &now {
            let unchanged = self
                .kept
                .get(handle)
                .is_some_and(|kept| !replaced(handle, kept) && kept == port);
            if !unchanged {
                events.push(Event::Present(port.clone()));
            }
        }
        self.kept = now;
        events
    }

    /// The `Ready` event, the first time the first listing is complete, and `None` after.
    pub(crate) fn finish_listing(&mut self) -> Option<Event> {
        (!std::mem::replace(&mut self.ready, true)).then_some(Event::Ready)
    }

    /// Whether the first listing is complete.
    pub(crate) fn is_ready(&self) -> bool {
        self.ready
    }

    /// The kept list, by handle.
    pub(crate) fn ports(&self) -> Vec<Port> {
        self.kept.values().cloned().collect()
    }

    /// The kept port with `handle`.
    pub(crate) fn get(&self, handle: PortHandle) -> Option<Port> {
        self.kept.get(&handle).cloned()
    }
}

/// Handles for the ports of a backend whose operating system gives none: a counter, never reused
/// in the process. Built under test until the backends that use it (Windows MIDI Services, WinMM
/// and Web MIDI) arrive.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct Handles<K: Ord> {
    next: u64,
    handles: BTreeMap<K, PortHandle>,
}

#[cfg(test)]
impl<K: Ord> Handles<K> {
    pub(crate) fn new() -> Self {
        Self {
            next: 0,
            handles: BTreeMap::new(),
        }
    }

    /// The handle of the port `key` names: the one it had, or a new one. A key that disappears and
    /// comes back keeps its handle, and no handle is given to two keys.
    pub(crate) fn handle(&mut self, key: K) -> PortHandle {
        let next = &mut self.next;
        *self.handles.entry(key).or_insert_with(|| {
            let handle = PortHandle::from(*next);
            *next += 1;
            handle
        })
    }
}

/// Each key with its occurrence: the position among the keys before it that are equal to it. Two
/// identical devices have the keys `(key, 0)` and `(key, 1)`, so a list that shifts when another
/// device goes keeps each device's key.
#[cfg(test)]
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
