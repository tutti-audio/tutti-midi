//! The client's kept list of ports, and the events that keep a reader of the list up to date.

use std::collections::BTreeMap;

use crate::{Error, Event, Port, PortDirection, PortId};

/// The list of ports as the events have reported it so far.
///
/// A backend looks at the operating system, then gives [`update`](Self::update) the whole list it
/// saw; the table updates itself and returns the events that tell a reader what changed. The
/// caller queues the events after the update, so [`ports`](Self::ports) and the events are one
/// reading.
#[derive(Debug, Default)]
pub(crate) struct PortTable {
    kept: BTreeMap<PortId, Port>,
    ready: bool,
}

impl PortTable {
    /// Makes `present`, the whole list of one look, the kept list, and returns the events:
    ///
    /// - `Gone` for each kept port that is not in `present`, whose identity is another in
    ///   `present` (the operating system gave its id to another device), or that `replaced`
    ///   names (a new owner the operating system's announcements told of, though the look
    ///   shows an identical one). An id is never reported under another identity without this
    ///   pair.
    /// - Then `Present` for each port of `present` that is new, was reported `Gone` above, or
    ///   differs from the kept one in its name, direction, protocol or endpoint. A port that is
    ///   unchanged reports nothing.
    pub(crate) fn update(
        &mut self,
        present: Vec<Port>,
        replaced: impl Fn(PortId) -> bool,
    ) -> Vec<Event> {
        let now: BTreeMap<PortId, Port> = present.into_iter().map(|port| (port.id, port)).collect();
        let is_replaced = |handle: &PortId, kept: &Port| {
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

    /// The listed port `id` that allows `direction`, for a call that opens it.
    ///
    /// # Errors
    ///
    /// [`Error::NotReady`] before the first listing is complete, [`Error::NotFound`] for an id
    /// that is not listed, and [`Error::WrongDirection`] for a port that does not allow
    /// `direction` (`Input` or `Output`).
    pub(crate) fn port(&self, handle: PortId, direction: PortDirection) -> Result<Port, Error> {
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
                id: handle,
                needed: direction,
            })
        }
    }

    /// Whether `id` is listed.
    pub(crate) fn contains(&self, handle: PortId) -> bool {
        self.kept.contains_key(&handle)
    }

    /// The `Ready` event, the first time the first listing is complete, and `None` after.
    pub(crate) fn finish_listing(&mut self) -> Option<Event> {
        (!std::mem::replace(&mut self.ready, true)).then_some(Event::Ready)
    }

    /// The kept list, by id.
    pub(crate) fn ports(&self) -> Vec<Port> {
        self.kept.values().cloned().collect()
    }
}

#[cfg(test)]
mod tests;
