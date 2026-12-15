//! [`Notify`]: the application's wake-up hook.

use std::fmt;
use std::sync::Arc;

use tutti_rt_panic::{Fuse, Fused};

/// The application's wake-up hook ([`Builder::notify`](crate::Builder::notify)).
#[derive(Clone)]
pub(crate) struct Notify(Arc<dyn Fn() + Send + Sync + 'static>);

impl Notify {
    pub(crate) fn new(hook: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(hook))
    }

    /// Calls the hook. The caller holds no lock of this crate.
    pub(crate) fn call(&self) {
        (self.0)();
    }

    /// Calls the hook and contains a panic of it, for a caller that has no guard of its own.
    /// Returns whether the hook returned.
    pub(crate) fn call_contained(&self) -> bool {
        !matches!(Fuse::new().run(|| self.call()), Fused::Panicked)
    }
}

impl fmt::Debug for Notify {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Notify(..)")
    }
}
