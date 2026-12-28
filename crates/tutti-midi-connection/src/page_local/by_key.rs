//! [`KeyedValue`]: a key, which may go to any thread, of a value in a table of the thread that
//! made it.

use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The values of this thread, each under a key that no other value of the program has.
type Values = RefCell<BTreeMap<u64, Rc<dyn Any>>>;

thread_local! {
    static VALUES: Values = RefCell::default();
}

/// Returns how many values the table of this thread has.
#[cfg(test)]
pub(crate) fn value_count() -> usize {
    VALUES.with_borrow(BTreeMap::len)
}

/// The key of a value. It is `Send` and `Sync` whatever the value is, which stays where it was
/// made and is out of reach on any other thread.
///
/// Dropped there, it removes the value. Dropped on another thread, it leaves it in the table.
pub(crate) struct KeyedValue<T: 'static> {
    key: u64,
    // As a function that returns one, which is `Send` and `Sync` for any `T`.
    value_type: PhantomData<fn() -> T>,
}

impl<T: 'static> KeyedValue<T> {
    pub(crate) fn new(value: T) -> Self {
        static NEXT_KEY: AtomicU64 = AtomicU64::new(0);
        let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
        let value: Rc<dyn Any> = Rc::new(RefCell::new(value));
        VALUES.with_borrow_mut(|values| values.insert(key, value));
        Self {
            key,
            value_type: PhantomData,
        }
    }

    /// Returns the value, taken out of the table so that nothing is borrowed while it is used.
    fn find(&self) -> Option<Rc<RefCell<T>>> {
        // A thread that is ending has no table any more.
        let value = VALUES.try_with(|values| values.borrow().get(&self.key).cloned());
        value.ok()??.downcast().ok()
    }

    /// Returns what `use_value` returns for the value, or `None` on another thread than the one
    /// that made it.
    pub(crate) fn with<R>(&self, use_value: impl FnOnce(&T) -> R) -> Option<R> {
        Some(use_value(&*self.find()?.borrow()))
    }

    /// As [`with`](Self::with), to change the value.
    pub(crate) fn with_mut<R>(&mut self, use_value: impl FnOnce(&mut T) -> R) -> Option<R> {
        self.with_shared_mut(use_value)
    }

    /// As [`with_mut`](Self::with_mut), through a shared handle. The value must not be in use.
    ///
    /// # Panics
    ///
    /// If it is.
    pub(crate) fn with_shared_mut<R>(&self, use_value: impl FnOnce(&mut T) -> R) -> Option<R> {
        Some(use_value(&mut *self.find()?.borrow_mut()))
    }

    /// Takes the value out, or `None` on another thread, and where it is in use.
    pub(crate) fn into_inner(self) -> Option<T> {
        let value = self.find()?;
        // Removes it from the table.
        drop(self);
        Rc::into_inner(value).map(RefCell::into_inner)
    }
}

impl<T: 'static> Drop for KeyedValue<T> {
    fn drop(&mut self) {
        let removed = VALUES.try_with(|values| values.borrow_mut().remove(&self.key));
        // The value can run any code when it is dropped, so the table is not borrowed.
        drop(removed);
    }
}

#[cfg(all(test, not(all(target_arch = "wasm32", target_os = "unknown"))))]
mod tests {
    use std::thread;

    use super::*;

    const fn assert_send_sync<T: Send + Sync>() {}
    // Also for a value that is neither.
    const _: () = assert_send_sync::<KeyedValue<Rc<u8>>>();

    #[test]
    fn a_value_is_in_reach_only_on_the_thread_that_made_it() {
        let value = KeyedValue::new(Rc::new(7));
        assert_eq!(value.with(|value| **value), Some(7));
        let elsewhere = thread::scope(|scope| {
            let elsewhere = scope.spawn(|| value.with(|value| **value));
            elsewhere.join().unwrap()
        });
        assert_eq!(elsewhere, None);
    }

    #[test]
    fn a_drop_removes_the_value_only_on_the_thread_that_made_it() {
        let kept = Rc::new(());
        let value = KeyedValue::new(Rc::clone(&kept));
        drop(value);
        assert_eq!(Rc::strong_count(&kept), 1);

        let value = KeyedValue::new(Rc::clone(&kept));
        let count = value_count();
        thread::scope(|scope| {
            scope.spawn(move || drop(value)).join().unwrap();
        });
        assert_eq!(value_count(), count);
        assert_eq!(Rc::strong_count(&kept), 2);
    }

    #[test]
    fn two_values_have_keys_of_their_own() {
        let mut first = KeyedValue::new(1);
        let second = KeyedValue::new(2);
        first.with_mut(|value| *value += 10);
        assert_eq!(first.into_inner(), Some(11));
        assert_eq!(second.with(|value| *value), Some(2));
    }
}
