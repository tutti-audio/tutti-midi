//! The client's list, kept from what the watcher reports.

use std::collections::BTreeMap;
use std::sync::Weak;

use tutti_midi_services::{Endpoint, Error as Binding, Notification, Operation};

use super::endpoint_info::{from_declared, protocol_of};
use super::error::map;
use crate::core::Core;
use crate::port_table::Handles;
use crate::{Error, OsPortIdentity, Port, PortDirection, PortHandle, Unavailable};

/// What a change of the watcher's comes to.
#[derive(Debug)]
pub(super) enum Applied {
    /// The client's list is as it was.
    Unchanged,
    /// The client's list is this one.
    List(Vec<Port>),
    /// The client ends on this error.
    Ended(Error),
}

/// The ports of the endpoints the watcher has reported, and the handles they were given. The
/// watcher's handler owns it and calls it one change at a time.
///
/// The service reports every endpoint present as added, then that the first pass is done. The
/// list is given to the client at that point, so `Ready` comes after a `Present` for each, and
/// at every change after it.
#[derive(Debug)]
pub(super) struct Listing {
    /// The client, which the handler does not keep alive: a handler that ran after the client was
    /// dropped finds none.
    core: Weak<Core>,
    handles: Handles<String>,
    kept: BTreeMap<PortHandle, Port>,
    enumerated: bool,
}

impl Listing {
    pub(super) fn new(core: Weak<Core>) -> Self {
        Self {
            core,
            handles: Handles::new(),
            kept: BTreeMap::new(),
            enumerated: false,
        }
    }

    /// One change the watcher reports. A change that could not be read, and the watcher stopping,
    /// end the client, since its list is then out of date.
    pub(super) fn deliver(&mut self, change: Result<Notification, Binding>) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
        // A client that failed, timed out or closed takes nothing more: no event, no hook.
        if core.is_closed() {
            return;
        }
        match self.apply(change) {
            Applied::Unchanged => {}
            Applied::Ended(error) => core.fail(error),
            Applied::List(ports) => {
                if core.list(ports, |_| false) {
                    core.notify_contained();
                }
            }
        }
    }

    /// What one change does to the list kept: the whole list to give the client, or the error that
    /// ends it, or nothing.
    ///
    /// The ports are given to the client once the first pass is done, and after every change that
    /// follows it, so `Ready` comes after a `Present` for each port present.
    pub(super) fn apply(&mut self, change: Result<Notification, Binding>) -> Applied {
        let listed = match change {
            Err(Binding::WatcherStopped) => {
                return Applied::Ended(Error::Unavailable(Unavailable::ServiceNotRunning));
            }
            Err(error) => return Applied::Ended(map(Operation::EventArguments, error)),
            Ok(Notification::Added(endpoint) | Notification::Updated(endpoint)) => {
                let port = self.port(endpoint);
                self.kept.insert(port.handle, port);
                self.enumerated
            }
            Ok(Notification::Removed(id)) => {
                let removed = self
                    .handles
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
        let protocol = protocol_of(&endpoint);
        let handle = self.handles.handle(endpoint.id.clone());
        let name = endpoint.name;
        Port {
            handle,
            identity: OsPortIdentity::MidiServices(endpoint.id),
            direction: PortDirection::Bidirectional,
            protocol,
            endpoint: endpoint
                .info
                .ok()
                .map(|declared| from_declared(&name, declared)),
            name,
        }
    }
}

#[cfg(test)]
mod tests;
