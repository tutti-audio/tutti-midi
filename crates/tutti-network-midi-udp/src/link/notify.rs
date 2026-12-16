//! [`Notify`]: the hook that tells the application an event may be waiting.

use std::sync::Arc;

/// The application's wake-up hook ([`Builder::notify`](crate::Builder::notify)).
#[derive(Clone)]
pub(crate) struct Notify(pub(crate) Arc<dyn Fn() + Send + Sync + 'static>);

impl core::fmt::Debug for Notify {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Notify(..)")
    }
}
