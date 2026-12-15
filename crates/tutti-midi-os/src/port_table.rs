//! The client's kept list of ports, and the events that keep a reader of the list up to date.

use std::collections::BTreeMap;

use crate::{Error, Event, Port, PortDirection, PortHandle};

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
    ///   `present` (the operating system gave its handle to another device), or that `replaced`
    ///   names (a new owner the operating system's announcements told of, though the look
    ///   shows an identical one). A handle is never reported under another identity without this
    ///   pair.
    /// - Then `Present` for each port of `present` that is new, was reported `Gone` above, or
    ///   differs from the kept one in its name, direction, protocol or endpoint. A port that is
    ///   unchanged reports nothing.
    pub(crate) fn update(
        &mut self,
        present: Vec<Port>,
        replaced: impl Fn(PortHandle) -> bool,
    ) -> Vec<Event> {
        let now: BTreeMap<PortHandle, Port> = present
            .into_iter()
            .map(|port| (port.handle, port))
            .collect();
        let is_replaced = |handle: &PortHandle, kept: &Port| {
            now.get(handle)
                .is_none_or(|port| port.identity != kept.identity)
                || replaced(*handle)
        };
        let mut events: Vec<Event> = self
            .kept
            .iter()
            .filter(|(handle, kept)| is_replaced(handle, kept))
            .map(|(handle, _)| Event::Gone(*handle))
            .collect();
        for (handle, port) in &now {
            let unchanged = self
                .kept
                .get(handle)
                .is_some_and(|kept| !is_replaced(handle, kept) && kept == port);
            if !unchanged {
                events.push(Event::Present(port.clone()));
            }
        }
        self.kept = now;
        events
    }

    /// The listed port `handle` that allows `direction`, for a call that opens it.
    ///
    /// # Errors
    ///
    /// [`Error::NotReady`] before the first listing is complete, [`Error::NotFound`] for a handle
    /// that is not listed, and [`Error::WrongDirection`] for a port that does not allow
    /// `direction` (`Input` or `Output`).
    pub(crate) fn port(&self, handle: PortHandle, direction: PortDirection) -> Result<Port, Error> {
        if !self.ready {
            return Err(Error::NotReady);
        }
        let port = self.kept.get(&handle).ok_or(Error::NotFound(handle))?;
        let allowed = match direction {
            PortDirection::Input => port.direction.is_input(),
            _ => port.direction.is_output(),
        };
        if allowed {
            Ok(port.clone())
        } else {
            Err(Error::WrongDirection {
                handle,
                needed: direction,
            })
        }
    }

    /// Whether `handle` is listed.
    pub(crate) fn has(&self, handle: PortHandle) -> bool {
        self.kept.contains_key(&handle)
    }

    /// The `Ready` event, the first time the first listing is complete, and `None` after.
    pub(crate) fn finish_listing(&mut self) -> Option<Event> {
        (!std::mem::replace(&mut self.ready, true)).then_some(Event::Ready)
    }

    /// The kept list, by handle.
    pub(crate) fn ports(&self) -> Vec<Port> {
        self.kept.values().cloned().collect()
    }
}

/// Handles for the ports of a backend whose operating system gives none: a counter, never reused
/// in the process.
#[cfg(any(services_backend, winmm_backend, test))]
#[derive(Debug)]
pub(crate) struct Handles<K: Ord> {
    next: u64,
    handles: BTreeMap<K, PortHandle>,
}

#[cfg(any(services_backend, winmm_backend, test))]
impl<K: Ord> Handles<K> {
    pub(crate) fn new() -> Self {
        Self {
            next: 0,
            handles: BTreeMap::new(),
        }
    }

    /// The handle `key` has, if it ever had one.
    #[cfg(any(services_backend, test))]
    pub(crate) fn get(&self, key: &K) -> Option<PortHandle> {
        self.handles.get(key).copied()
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
