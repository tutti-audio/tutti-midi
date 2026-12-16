//! The sequencer clients this crate opened, which a listing skips so the application's own ports
//! are never offered back.

use std::collections::BTreeSet;
use std::sync::Arc;

use tutti_alsa::{ClientId, MAX_CLIENT_NAME};
use tutti_rt_lock::Mutex;

/// The set of the sequencer clients this crate opened.
#[derive(Clone, Debug, Default)]
pub(super) struct OwnClients(Arc<Mutex<BTreeSet<ClientId>>>);

/// A client of this crate's, in the [`OwnClients`] until it is dropped.
#[derive(Debug)]
pub(super) struct OwnClient {
    clients: OwnClients,
    id: ClientId,
}

impl OwnClients {
    /// Notes that `id` is a client of this crate's, until the returned guard drops.
    pub(super) fn add(&self, id: ClientId) -> OwnClient {
        self.0.lock().insert(id);
        OwnClient {
            clients: self.clone(),
            id,
        }
    }

    /// Whether `id` is a client of this crate's.
    pub(super) fn contains(&self, id: ClientId) -> bool {
        self.0.lock().contains(&id)
    }
}

impl Drop for OwnClient {
    fn drop(&mut self) {
        self.clients.0.lock().remove(&self.id);
    }
}

/// The name of a client opened for an input or an output: the client's name and `suffix`, cut at
/// a character boundary to the [`MAX_CLIENT_NAME`] bytes a sequencer client name keeps.
pub(super) fn client_name(name: &str, suffix: &str) -> String {
    let room = MAX_CLIENT_NAME.saturating_sub(suffix.len());
    let mut base = name.to_owned();
    base.truncate(base.floor_char_boundary(room));
    base + suffix
}

#[cfg(test)]
mod tests;
