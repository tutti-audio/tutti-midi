//! [`SharedConfig`]: the config of a connection, as the app set it and as the ports follow it.

use tutti_rt_lock::Mutex;

/// The config that a connection and the thread of `Ports` share. The app sets it without any
/// other lock, so from the connection's own function too, and the thread applies it.
pub(crate) struct SharedConfig<C>(Mutex<SetAndApplied<C>>);

struct SetAndApplied<C> {
    set: C,
    /// What the ports of the connection follow. Until it is what was set, that is pending.
    applied: C,
}

impl<C: Clone + PartialEq> SharedConfig<C> {
    pub(crate) fn new(config: C) -> Self {
        Self(Mutex::new(SetAndApplied {
            set: config.clone(),
            applied: config,
        }))
    }

    /// Returns the config that was set last.
    pub(crate) fn get(&self) -> C {
        self.0.lock().set.clone()
    }

    pub(crate) fn set(&self, config: C) {
        self.0.lock().set = config;
    }

    pub(super) fn applied(&self) -> C {
        self.0.lock().applied.clone()
    }

    /// Returns the config that was set and is not applied yet.
    pub(super) fn pending(&self) -> Option<C> {
        let config = self.0.lock();
        (config.set != config.applied).then(|| config.set.clone())
    }

    pub(super) fn is_pending(&self) -> bool {
        let config = self.0.lock();
        config.set != config.applied
    }

    pub(super) fn mark_applied(&self, config: C) {
        self.0.lock().applied = config;
    }
}
