//! The client's list, kept from what the monitor reports.

use std::collections::BTreeMap;
use tutti_midi_services::{Endpoint, Error as Binding, Notification, Operation};

use super::endpoint_info::{endpoint_info_of, protocol_of, protocols_of};
use super::error::os_error;
use crate::custom::Context;
use crate::port_ids::PortIds;
use crate::{Error, OsPortIdentity, Port, PortDirection, PortId, Unavailable};

/// What a change of the monitor's comes to.
#[derive(Debug)]
pub(super) enum Applied {
    /// The client's list is as it was.
    Unchanged,
    /// The client's list is this one.
    List(Vec<Port>),
    /// The client ends on this error.
    Ended(Error),
}

/// The ports of the endpoints the monitor has reported, and the ids they were given. The
/// monitor's handler owns it and calls it one change at a time.
///
/// The service reports every endpoint present as added, then that the first pass is done. The
/// list is given to the client at that point, so `Ready` comes after a `Present` for each, and
/// at every change after it.
#[derive(Debug)]
pub(super) struct Listing {
    /// The client's context: a handler that runs after the client closed finds it closed.
    context: Context,
    ids: PortIds<String>,
    kept: BTreeMap<PortId, Port>,
    enumerated: bool,
}

impl Listing {
    pub(super) fn new(context: Context) -> Self {
        Self {
            context,
            ids: PortIds::new(),
            kept: BTreeMap::new(),
            enumerated: false,
        }
    }

    /// One change the monitor reports. A change that could not be read, and the monitor stopping,
    /// end the client, since its list is then out of date.
    pub(super) fn deliver(&mut self, change: Result<Notification, Binding>) {
        match self.apply(change) {
            Applied::Unchanged => {}
            Applied::Ended(error) => self.context.fail(error),
            Applied::List(ports) => self.context.list(crate::custom::Listing::new(ports)),
        }
    }

    /// What one change does to the list kept: the whole list to give the client, or the error that
    /// ends it, or nothing.
    ///
    /// The ports are given to the client once the first pass is done, and after every change that
    /// follows it, so `Ready` comes after a `Present` for each port present.
    pub(super) fn apply(&mut self, change: Result<Notification, Binding>) -> Applied {
        let listed = match change {
            Err(Binding::MonitorStopped) => {
                return Applied::Ended(Error::Unavailable(Unavailable::ServiceNotRunning));
            }
            Err(error) => return Applied::Ended(os_error(Operation::EventArguments, error)),
            Ok(Notification::Added(endpoint) | Notification::Updated(endpoint)) => {
                let port = self.port(endpoint);
                self.kept.insert(port.id, port);
                self.enumerated
            }
            Ok(Notification::Removed(id)) => {
                let removed = self
                    .ids
                    .get(&id)
                    .is_some_and(|handle| self.kept.remove(&handle).is_some());
                removed && self.enumerated
            }
            Ok(Notification::EnumerationCompleted) => {
                self.enumerated = true;
                true
            }
            // A change this crate was not written for is not a change of the list.
            Ok(_) => false,
        };
        if listed {
            Applied::List(self.kept.values().cloned().collect())
        } else {
            Applied::Unchanged
        }
    }

    /// The port of `endpoint`: one port that reads and writes it, under the handle its id has.
    fn port(&mut self, endpoint: Endpoint) -> Port {
        let (protocols, protocol) = (protocols_of(&endpoint), protocol_of(&endpoint));
        let id = self.ids.id(endpoint.id.clone());
        let name = endpoint.name;
        Port {
            id,
            identity: OsPortIdentity::MidiServices(endpoint.id),
            direction: PortDirection::Bidirectional,
            protocols,
            protocol,
            endpoint: endpoint.info.ok().map(|info| endpoint_info_of(&name, info)),
            name,
        }
    }
}

#[cfg(test)]
mod tests;
