//! [`WasmNotSend`]: a bound that is `Send` except on the web.

/// A bound that means `Send` everywhere except on `wasm32-unknown-unknown`, where it means
/// nothing.
///
/// It is for a function that one thread at a time calls, such as one that receives events. On
/// the web such a function has to be able to keep a browser's objects (`web_sys`), which cannot
/// cross threads. Where it also has to be `Sync`, use
/// [`WasmNotSendSync`](crate::custom::WasmNotSendSync).
///
/// Every `Send` type implements it, and on the web every type does.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::custom::WasmNotSend;
///
/// fn keep(on_event: impl FnMut(u32) + WasmNotSend + 'static) {
///     # let _ = on_event;
/// }
/// keep(|number| println!("{number}"));
/// ```
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub trait WasmNotSend: Send {}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
impl<T: Send> WasmNotSend for T {}

/// A bound that means `Send` everywhere except on `wasm32-unknown-unknown`, where it means
/// nothing.
///
/// This is the definition the web builds: it asks for nothing, and every type implements it.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub trait WasmNotSend {}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
impl<T> WasmNotSend for T {}
