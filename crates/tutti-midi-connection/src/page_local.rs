//! [`PageLocal`]: a value that stays on the thread that made it, behind a handle that may go
//! anywhere. What a browser gives cannot cross threads, and what an app holds has to.
//!
//! Where nothing is so bound, the handle simply is the value.

#[cfg(any(all(target_arch = "wasm32", target_os = "unknown"), test))]
mod by_key;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub(crate) use by_key::KeyedValue as PageLocal;
#[cfg(all(test, target_arch = "wasm32", target_os = "unknown"))]
pub(crate) use by_key::value_count;

/// The value itself, where it can cross threads as it is.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) struct PageLocal<T>(T);

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
impl<T> PageLocal<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(value)
    }

    /// Returns what `use_value` returns for the value: always here, and in a web page `None` on
    /// another thread than the one that made it.
    pub(crate) fn with<R>(&self, use_value: impl FnOnce(&T) -> R) -> Option<R> {
        Some(use_value(&self.0))
    }

    /// As [`with`](Self::with), to change the value.
    pub(crate) fn with_mut<R>(&mut self, use_value: impl FnOnce(&mut T) -> R) -> Option<R> {
        Some(use_value(&mut self.0))
    }

    /// Returns the value, under the rule of [`with`](Self::with).
    pub(crate) fn into_inner(self) -> Option<T> {
        Some(self.0)
    }
}
