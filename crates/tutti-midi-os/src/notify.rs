//! [`Notify`]: the application's wake-up hook.

use std::fmt;
use std::sync::Arc;

use tutti_rt_panic::{Fuse, Fused};

use crate::custom::WasmNotSendSync;

/// A wake-up hook: `Send` and `Sync` everywhere but `wasm32-unknown-unknown`, where nothing crosses
/// threads and a hook may hold the page's own objects.
pub(crate) trait Hook: Fn() + WasmNotSendSync + 'static {}

impl<T: Fn() + WasmNotSendSync + 'static> Hook for T {}

/// The application's wake-up hook ([`Builder::notify`](crate::Builder::notify)).
#[derive(Clone)]
pub(crate) struct Notify(Arc<dyn Hook>);

impl Notify {
    pub(crate) fn new(hook: impl Fn() + WasmNotSendSync + 'static) -> Self {
        Self(Arc::new(hook))
    }

    /// Calls the hook. The caller holds no lock of this crate.
    pub(crate) fn call(&self) {
        (self.0)();
    }

    /// Calls the hook and contains a panic of it, for a caller that has no guard of its own.
    /// Returns whether the hook returned.
    pub(crate) fn call_contained(&self) -> bool {
        !matches!(
            Fuse::new().run(|| self.call()),
            Fused::Panicked(_) | Fused::AlsoPanicked(_)
        )
    }
}

impl fmt::Debug for Notify {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Notify(..)")
    }
}
